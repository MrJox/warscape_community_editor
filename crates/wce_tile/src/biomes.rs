//! Biomes (docs/plans/auto_detail.md, C): a kind of ground laid in areas of a tile. A biome is its trees, bushes, undergrowth and rocks (a
//! set by name, or keys inline), how dense each is, how far apart the trees stand and how far the bushes, an edge band (towards an area's
//! boundary the trees get smaller and sparser, the bushes and the undergrowth denser, so that a wood does not end at a line) and texture rules (`texture_rules`) that apply inside its
//! areas.
//!
//! The editor's files, as the vegetation sets: a preset is `<name>.wce` in the projects' `raw_data/art/biomes`; a tile keeps the biomes its
//! areas use in [`FILE`] beside its `tile.wce`. Their text:
//!
//! ```text
//! <BIOME wce_version="1" name="Pine forest" trees="keys:pine.pine_h spruce.spruce_g" undergrowth="set:dry shrubs" rocks=""
//!        tree_density="0.02" tree_spacing="4" undergrowth_density="0.08" rock_density="0.004" edge="12" edge_tree_scale="0.6"
//!        edge_tree_density="0.4" edge_undergrowth="2" tree_scale="0.85 1.15" undergrowth_scale="0.8 1.2" rock_scale="0.8 1.5">
//!     <rule name="Needles" group="forest" variation="1"/>
//! </BIOME>
//! ```
//!
//! Densities are per square metre; a tile's file holds several `<BIOME>` elements under a `<BIOMES>` root. `rock_scale` is written only
//! when it is not `1 1`, and `bushes`, `bush_density`, `bush_spacing`, `bush_scale` and `edge_bushes` only when one of them is not what a
//! biome without bushes has; `exclude_water="1"` and `exclude_buildings="0"`, `exclude_zones="0"` (a file without them: in the water too, off the buildings and the exclusion polygons; a file without it: rocks at their model's size); so are a shore biome's sizes of its water's own buildings
//! (`ford_stone_scale`, `rapids_scale`, `falls_rock_scale`, `end_rock_scale`: `crate::shores::FeatureSizes`).

use std::path::{Path, PathBuf};

use wce_formats::xml_doc::XmlDoc;

use crate::layers::{Area, Band, Draw, FULL, Grid, Group, Keys, Kind, Lay, Layer, Num, Pick, Place, Plain, Size, Span, Stand, lay};
use crate::placing::Placed;
use crate::texture_rules::Rule;
use crate::vegetation_sets::{SetEntry, VegetationSet};

/// The biomes of a tile, beside its `tile.wce`.
pub const FILE: &str = "biomes.wce";

/// An area of a biome is a `VegetationExclusionPolygonInstance` with these (docs/plans/auto_detail.md, C): the biome's name and the area's
/// seed. TEd and BOB get a plain exclusion polygon (`project_files::to_ted` drops them).
pub const BIOME_ATTR: &str = "wce_biome";
pub const SEED_ATTR: &str = "wce_biome_seed";

/// The type an area is.
pub const AREA_TYPE: &str = "VegetationExclusionPolygonInstance";

/// The built-in biomes' folder name in the preset list: they have no file.
pub const BUILTIN_FOLDER: &str = "(built in)";

/// What a biome puts of one sort: a set by name (trees, or buildings for the rocks), or keys inline (each as likely).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Props {
    pub set: String,
    pub keys: Vec<String>,
}

impl Props {
    fn keys(keys: &str) -> Self {
        Self { set: String::new(), keys: keys.split_whitespace().map(str::to_owned).collect() }
    }

    /// `set:<name>`, `keys:<key> <key>...`, or empty.
    #[must_use]
    pub fn text(&self) -> String {
        if !self.set.is_empty() {
            format!("set:{}", self.set)
        } else if !self.keys.is_empty() {
            format!("keys:{}", self.keys.join(" "))
        } else {
            String::new()
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Self {
        if let Some(set) = text.strip_prefix("set:") {
            Self { set: set.trim().to_owned(), keys: vec![] }
        } else {
            Self::keys(text.strip_prefix("keys:").unwrap_or(text))
        }
    }

    /// As a set: the named one among `sets`, else the keys; empty when neither is there.
    #[must_use]
    pub fn resolve(&self, sets: &[VegetationSet]) -> VegetationSet {
        if self.set.is_empty() {
            VegetationSet::from_keys("", self.keys.iter().map(String::as_str))
        } else {
            sets.iter().find(|s| s.name == self.set).cloned().unwrap_or_default()
        }
    }
}

/// A biome.
#[derive(Clone, Debug, PartialEq)]
pub struct Biome {
    pub name: String,

    /// Its preset file and folder below `biomes` (none: built in, or a tile's copy).
    pub folder: String,
    pub path: Option<PathBuf>,

    pub trees: Props,

    /// Bushes: with their own density and spacing, under the trees' crowns too.
    pub bushes: Props,

    /// The small plants of the floor.
    pub undergrowth: Props,

    /// Rocks: buildings.
    pub rocks: Props,

    /// Per square metre, inside past the edge band.
    pub tree_density: f32,
    pub bush_density: f32,
    pub undergrowth_density: f32,
    pub rock_density: f32,

    /// Metres the trees keep from each other at least.
    pub tree_spacing: f32,

    /// Metres the bushes keep from each other at least (not from the trees: only off their trunks).
    pub bush_spacing: f32,

    /// Metres in from the boundary the edge band reaches. At the boundary the trees are `edge_tree_scale` times their size and
    /// `edge_tree_density` times as many, the bushes `edge_bushes` and the undergrowth
    /// `edge_undergrowth` times as dense; inside, as the biome says. Smoothly between.
    pub edge: f32,
    pub edge_tree_scale: f32,
    pub edge_tree_density: f32,
    pub edge_bushes: f32,
    pub edge_undergrowth: f32,

    pub tree_scale: (f32, f32),
    pub bush_scale: (f32, f32),
    pub undergrowth_scale: (f32, f32),

    /// The rocks' sizes (times the model's), written as their buildings' scale: the game draws it with twdll's building scale
    /// (docs/plans/building_scale.md), else at the model's size.
    pub rock_scale: (f32, f32),

    /// The shares of its height over the ground a rock is sunk by, least and most (0 .. `rock_plants::SINK_MOST`), each its own.
    pub rock_sink: (f32, f32),

    /// How many of the plants of the undergrowth near a rock move to its base (0 .. 1; `crate::rock_plants`). 0: they and the trees stand
    /// wherever they fall, in the rocks too.
    pub rock_plants: f32,

    /// Whether nothing of it stands in the tile's water: under a river's or a lake's surface, or the sea's.
    pub exclude_water: bool,

    /// Whether nothing of it stands in a building or against its walls.
    pub exclude_buildings: bool,

    /// Whether nothing of it stands inside the tile's vegetation exclusion polygons (those of no biome).
    pub exclude_zones: bool,

    /// Texture rules laid inside its areas (a shore biome: along its waters, `edge` metres out from them).
    pub rules: Vec<Rule>,

    /// A shore biome (docs/plans/shore_biomes.md): laid along a river's, a lake's or the coast's water, its `layers` only (not drawn as
    /// areas).
    pub shore: bool,

    /// Layers of its own (`crate::layers`): a shore biome's.
    pub layers: Vec<Layer>,

    /// A shore biome's sizes of its water's own buildings (fords' stones, rapids, waterfalls' and cliff banks' rocks), as `rock_scale`.
    pub feature_sizes: crate::shores::FeatureSizes,
}

impl Default for Biome {
    fn default() -> Self {
        Self {
            name: String::new(),
            folder: String::new(),
            path: None,
            trees: Props::default(),
            bushes: Props::default(),
            undergrowth: Props::default(),
            rocks: Props::default(),
            tree_density: 1.0 / 50.0,
            bush_density: 1.0 / 25.0,
            undergrowth_density: 1.0 / 12.0,
            rock_density: 0.0,
            tree_spacing: 4.0,
            bush_spacing: 1.5,
            edge: 12.0,
            edge_tree_scale: 0.6,
            edge_tree_density: 0.4,
            edge_bushes: 2.0,
            edge_undergrowth: 2.0,
            tree_scale: (0.7, 1.3),
            bush_scale: (0.8, 1.2),
            undergrowth_scale: (0.8, 1.2),
            rock_scale: (1.0, 1.0),
            rock_sink: (0.0, 0.0),
            rock_plants: 0.0,
            exclude_water: true,
            exclude_buildings: true,
            exclude_zones: true,
            rules: vec![],
            shore: false,
            layers: vec![],
            feature_sizes: crate::shores::FeatureSizes::default(),
        }
    }
}

/// The folder of the presets in a raw_data folder (the projects').
#[must_use]
pub fn presets_root(raw_data: &Path) -> PathBuf {
    raw_data.join("art").join("biomes")
}

/// Its sets, resolved: what [`generate`] puts.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub trees: VegetationSet,
    pub bushes: VegetationSet,
    pub undergrowth: VegetationSet,
    pub rocks: VegetationSet,

    /// The rocks' shapes, for the plants round them (`Biome::rock_plants`) and their sinking: the caller's, who has the models. None: they
    /// stay.
    pub bases: crate::rock_plants::Bases,
}

impl Biome {
    /// Its sets resolved among `sets` (trees, bushes and undergrowth among the vegetation sets, rocks among the building sets: the caller's).
    #[must_use]
    pub fn resolve(&self, sets: &[VegetationSet]) -> Resolved {
        Resolved {
            trees: self.trees.resolve(sets),
            bushes: self.bushes.resolve(sets),
            undergrowth: self.undergrowth.resolve(sets),
            rocks: self.rocks.resolve(sets),
            bases: crate::rock_plants::Bases::default(),
        }
    }

    /// Its element's text, each line after `indent`.
    #[must_use]
    pub fn element_text(&self, indent: &str) -> String {
        let num = |v: f32| crate::ted_scene::format_number(f64::from(v));
        let pair = |(a, b): (f32, f32)| format!("{} {}", num(a), num(b));
        let mut out = format!(
            "{indent}<BIOME {}=\"{}\" name=\"{}\" trees=\"{}\" undergrowth=\"{}\" rocks=\"{}\" tree_density=\"{}\" tree_spacing=\"{}\" \
             undergrowth_density=\"{}\" rock_density=\"{}\" edge=\"{}\" edge_tree_scale=\"{}\" edge_tree_density=\"{}\" \
             edge_undergrowth=\"{}\" tree_scale=\"{}\" undergrowth_scale=\"{}\"",
            crate::project_files::WCE_VERSION_ATTR,
            crate::project_files::WCE_VERSION,
            escape(&self.name),
            escape(&self.trees.text()),
            escape(&self.undergrowth.text()),
            escape(&self.rocks.text()),
            num(self.tree_density),
            num(self.tree_spacing),
            num(self.undergrowth_density),
            num(self.rock_density),
            num(self.edge),
            num(self.edge_tree_scale),
            num(self.edge_tree_density),
            num(self.edge_undergrowth),
            pair(self.tree_scale),
            pair(self.undergrowth_scale),
        );
        // A biome made before bushes were a sort of their own reads and writes as it did.
        let d = Self::default();
        let bushes = |b: &Self| (b.bushes.clone(), b.bush_density, b.bush_spacing, b.bush_scale, b.edge_bushes);
        if bushes(self) != bushes(&d) {
            out += &format!(
                " bushes=\"{}\" bush_density=\"{}\" bush_spacing=\"{}\" bush_scale=\"{}\" edge_bushes=\"{}\"",
                escape(&self.bushes.text()),
                num(self.bush_density),
                num(self.bush_spacing),
                pair(self.bush_scale),
                num(self.edge_bushes),
            );
        }

        if self.rock_scale != (1.0, 1.0) {
            out += &format!(" rock_scale=\"{}\"", pair(self.rock_scale));
        }

        if self.rock_sink != (0.0, 0.0) {
            out += &format!(" rock_sink=\"{}\"", pair(self.rock_sink));
        }

        if self.rock_plants != 0.0 {
            out += &format!(" rock_plants=\"{}\"", num(self.rock_plants));
        }

        // As a biome of before it was asked has them: in the water, off the buildings.
        if self.exclude_water {
            out += " exclude_water=\"1\"";
        }

        if !self.exclude_buildings {
            out += " exclude_buildings=\"0\"";
        }

        if !self.exclude_zones {
            out += " exclude_zones=\"0\"";
        }

        if self.shore {
            out += " shore=\"1\"";
        }

        for (attr, range) in crate::shores::FeatureSizes::ATTRS.iter().zip(self.feature_sizes.ranges()) {
            if range != (1.0, 1.0) {
                out += &format!(" {attr}=\"{}\"", pair(range));
            }
        }

        if self.rules.is_empty() && self.layers.is_empty() {
            out += "/>\n";
        } else {
            out += ">\n";
            for l in &self.layers {
                out += &l.element_text(&format!("{indent}    "));
            }

            out += &crate::texture_rules::rule_lines(&self.rules, &format!("{indent}    "));
            out += &format!("{indent}</BIOME>\n");
        }

        out
    }

    /// The biome of a `<BIOME>` element of a document (its rules: the `<rule>` elements after it, up to the next `<BIOME>`).
    fn from_element(doc: &XmlDoc, e: usize) -> Self {
        let d = Self::default();
        let num = |n: &str, or: f32| doc.get(e, n).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(or);
        let pair = |n: &str, or: (f32, f32)| {
            doc.get(e, n)
                .and_then(|v| {
                    let mut p = v.split_whitespace().map(str::parse::<f32>);
                    Some((p.next()?.ok()?, p.next()?.ok()?))
                })
                .unwrap_or(or)
        };
        let els = doc.elements();
        let end = (e + 1..els.len()).find(|&i| els[i].name == "BIOME").unwrap_or(els.len());
        let rules =
            crate::texture_rules::rules_in(doc).into_iter().zip(rule_elements(doc)).filter(|(_, i)| (e..end).contains(i)).map(|(r, _)| r);
        Self {
            name: doc.get(e, "name").unwrap_or_default(),
            folder: String::new(),
            path: None,
            trees: Props::parse(&doc.get(e, "trees").unwrap_or_default()),
            bushes: Props::parse(&doc.get(e, "bushes").unwrap_or_default()),
            undergrowth: Props::parse(&doc.get(e, "undergrowth").unwrap_or_default()),
            rocks: Props::parse(&doc.get(e, "rocks").unwrap_or_default()),
            tree_density: num("tree_density", d.tree_density),
            bush_density: num("bush_density", d.bush_density),
            undergrowth_density: num("undergrowth_density", d.undergrowth_density),
            rock_density: num("rock_density", d.rock_density),
            tree_spacing: num("tree_spacing", d.tree_spacing),
            bush_spacing: num("bush_spacing", d.bush_spacing),
            edge: num("edge", d.edge),
            edge_tree_scale: num("edge_tree_scale", d.edge_tree_scale),
            edge_tree_density: num("edge_tree_density", d.edge_tree_density),
            edge_bushes: num("edge_bushes", d.edge_bushes),
            edge_undergrowth: num("edge_undergrowth", d.edge_undergrowth),
            tree_scale: pair("tree_scale", d.tree_scale),
            bush_scale: pair("bush_scale", d.bush_scale),
            undergrowth_scale: pair("undergrowth_scale", d.undergrowth_scale),
            rock_scale: pair("rock_scale", d.rock_scale),
            rock_sink: pair("rock_sink", d.rock_sink),
            rock_plants: num("rock_plants", d.rock_plants),
            exclude_water: doc.get(e, "exclude_water").as_deref().map(str::trim) == Some("1"),
            exclude_buildings: doc.get(e, "exclude_buildings").as_deref().map(str::trim) != Some("0"),
            exclude_zones: doc.get(e, "exclude_zones").as_deref().map(str::trim) != Some("0"),
            rules: rules.collect(),
            shore: doc.get(e, "shore").as_deref().map(str::trim) == Some("1"),
            layers: (e + 1..end).filter(|&i| els[i].name == "layer").filter_map(|i| Layer::from_attrs(&|k: &str| doc.get(i, k))).collect(),
            feature_sizes: {
                let mut f = d.feature_sizes;
                for (attr, range) in crate::shores::FeatureSizes::ATTRS.iter().zip(f.ranges_mut()) {
                    *range = pair(attr, *range);
                }
                f
            },
        }
    }

    /// Reads a preset file.
    ///
    /// # Errors
    ///
    /// The file can't be read or is not a biome.
    pub fn load(path: &Path, root: &Path) -> Result<Self, String> {
        let mut all =
            parse(&std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut b = all.drain(..).next().ok_or_else(|| format!("{}: no biome", path.display()))?;
        b.name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        b.folder =
            path.parent().and_then(|p| p.strip_prefix(root).ok()).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        b.path = Some(path.to_path_buf());
        Ok(b)
    }

    /// Writes the preset to its file (its folders too).
    ///
    /// # Errors
    ///
    /// A built-in biome (no file), or the file can't be written.
    pub fn save(&self) -> Result<(), String> {
        let path = self.path.as_ref().ok_or("a built-in biome has no file")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }

        wce_foundation::files::write_replacing(path, self.element_text("")).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// The indices of the `<rule>` elements, in order (as `texture_rules::rules_in` gives them).
fn rule_elements(doc: &XmlDoc) -> Vec<usize> {
    doc.elements().iter().enumerate().filter(|(_, el)| el.name == "rule").map(|(i, _)| i).collect()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The biomes of a text: one `<BIOME>` (a preset's file) or several under `<BIOMES>` (a tile's).
///
/// # Errors
///
/// It is not XML, or holds no biome.
pub fn parse(bytes: &[u8]) -> Result<Vec<Biome>, String> {
    let doc = XmlDoc::parse(bytes.to_vec()).map_err(|e| e.to_string())?;
    let els = doc.elements();
    if els.first().is_none_or(|e| e.name != "BIOME" && e.name != "BIOMES") {
        return Err("not a biome".to_owned());
    }

    Ok((0..els.len()).filter(|&e| els[e].name == "BIOME").map(|e| Biome::from_element(&doc, e)).collect())
}

/// A tile's file of biomes.
#[must_use]
pub fn text(biomes: &[Biome]) -> Vec<u8> {
    text_with(biomes, None)
}

/// A tile's file of biomes and its sea coast's setting.
#[must_use]
pub fn text_with(biomes: &[Biome], coast: Option<&Coast>) -> Vec<u8> {
    let mut out = format!("<BIOMES {}=\"{}\">\n", crate::project_files::WCE_VERSION_ATTR, crate::project_files::WCE_VERSION);
    if let Some(c) = coast {
        out += &c.element_text("    ");
    }

    for b in biomes {
        out += &b.element_text("    ");
    }

    out += "</BIOMES>\n";
    out.into_bytes()
}

/// A tile's sea coast (docs/plans/shore_biomes.md, step 7), kept in its [`FILE`]: the shore biome laid along its coastline (one of
/// `crate::shores::COAST_PRESETS` or a tile's own), how much of each group (`crate::shores::AMOUNTS` names, as a river's rows) and its
/// seed. None: no coast shore.
///
/// ```text
/// <COAST biome="Rocky coast" reeds="some" stones="some" decals="some" bed_decals="some" seed="0"/>
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Coast {
    pub biome: String,
    pub reeds: String,
    pub stones: String,
    pub decals: String,
    pub bed_decals: String,
    pub seed: u64,
}

impl Coast {
    /// A coast of a biome, every amount `some`, seed 0.
    #[must_use]
    pub fn new(biome: &str) -> Self {
        let some = "some".to_owned();
        Self { biome: biome.to_owned(), reeds: some.clone(), stones: some.clone(), decals: some.clone(), bed_decals: some, seed: 0 }
    }

    fn element_text(&self, indent: &str) -> String {
        format!(
            "{indent}<COAST biome=\"{}\" reeds=\"{}\" stones=\"{}\" decals=\"{}\" bed_decals=\"{}\" seed=\"{}\"/>\n",
            escape(&self.biome),
            escape(&self.reeds),
            escape(&self.stones),
            escape(&self.decals),
            escape(&self.bed_decals),
            self.seed
        )
    }
}

/// The sea coast's setting in a tile's file of biomes ([`Coast`]); none when it has none (or the file does not read).
#[must_use]
pub fn parse_coast(bytes: &[u8]) -> Option<Coast> {
    let doc = XmlDoc::parse(bytes.to_vec()).ok()?;
    let e = doc.elements().iter().position(|e| e.name == "COAST")?;
    let get = |n: &str| doc.get(e, n).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()).unwrap_or_else(|| "some".to_owned());
    Some(Coast {
        biome: doc.get(e, "biome").map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())?,
        reeds: get("reeds"),
        stones: get("stones"),
        decals: get("decals"),
        bed_decals: get("bed_decals"),
        seed: doc.get(e, "seed").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
    })
}

/// The built-in biomes, from Attila's kit vegetation (keys as the kit's tiles use them; the editor converts them for a tile's climate).
#[must_use]
pub fn builtin() -> Vec<Biome> {
    let rocks = Props::keys("gaul_rock_01 gaul_rock_02");
    let forest_floor =
        |name: &str| Rule { name: name.to_owned(), group: "forest".to_owned(), variation: 1.0, strength: 0.8, ..Rule::default() };
    let mut out = vec![
        Biome {
            name: "Broadleaf wood".to_owned(),
            trees: Props::keys("oak.oak_g oak.oak_f beech.beech_e beech.beech_f birch.birch_d birch.birch_e"),
            bushes: Props::keys("shrubs.shrub_rosec shrubs.shrub_roseb"),
            undergrowth: Props::keys("shrubs.shrub_burdockb shrubs.shrub_tansyb shrubs.shrub_flowerb"),
            rocks: rocks.clone(),
            tree_density: 0.035,
            bush_density: 0.04,
            undergrowth_density: 0.06,
            tree_spacing: 2.0,
            bush_spacing: 1.2,
            rock_density: 1.0 / 1000.0,
            rock_scale: (0.6, 1.4),
            rock_sink: (0.0, 0.6),
            rock_plants: 0.75,
            rules: vec![forest_floor("Leaf litter")],
            ..Biome::default()
        },
        Biome {
            name: "Pine forest".to_owned(),
            trees: Props::keys("pine.pine_h pine.pine_g spruce.spruce_g spruce.spruce_f spruce.spruce_e"),
            bushes: Props::keys("shrubs.shrub_dryshrubb shrubs.shrub_dryshrubc"),
            undergrowth: Props::keys("shrubs.shrub_tallflowerb"),
            rocks,
            tree_density: 0.05,
            bush_density: 0.04,
            undergrowth_density: 0.03,
            rock_density: 1.0 / 1000.0,
            rock_scale: (0.6, 1.4),
            rock_sink: (0.0, 0.6),
            rock_plants: 0.75,
            tree_spacing: 1.5,
            bush_spacing: 1.2,
            rules: vec![forest_floor("Needles")],
            ..Biome::default()
        },
        Biome {
            name: "Olive grove".to_owned(),
            trees: Props::keys("olive.olive_d olive.olive_c"),
            bushes: Props::keys("shrubs_med.shruba_a shrubs_med.shruba_c"),
            undergrowth: Props::keys("shrubs_med.yellow_flowera shrubs_med.white_flowera"),
            tree_density: 0.02,
            bush_density: 0.04,
            undergrowth_density: 0.03,
            tree_spacing: 4.0,
            edge: 6.0,
            edge_tree_scale: 0.85,
            edge_tree_density: 0.8,
            edge_bushes: 1.5,
            edge_undergrowth: 1.5,
            ..Biome::default()
        },
        Biome {
            name: "Reeds and marsh".to_owned(),
            trees: Props::keys("poplar.poplar_e rowan.rowan_d"),
            undergrowth: Props::keys("shrub_calamus.shrub_calamus_a shrubs_med.water_a"),
            tree_density: 1.0 / 400.0,
            undergrowth_density: 1.0 / 4.0,
            tree_spacing: 8.0,
            edge: 5.0,
            exclude_water: false,
            edge_undergrowth: 0.6,
            rules: vec![Rule {
                name: "Mud".to_owned(),
                group: "mud|mud_a|mud_b".to_owned(),
                variation: 0.0,
                strength: 0.7,
                ..Rule::default()
            }],
            ..Biome::default()
        },
        Biome {
            name: "Palm grove".to_owned(),
            trees: Props::keys("palm_date.palm_date_f palm_date.palm_date_g palm_date.palm_date_e palm_date.palm_date_d"),
            bushes: Props::keys("shrubs_med.shrubb_a"),
            undergrowth: Props::keys("shrubs_desert.papyrus_a shrubs_desert.papyrus_b"),
            tree_density: 0.035,
            bush_density: 0.025,
            undergrowth_density: 0.03,
            tree_spacing: 2.0,
            edge: 8.0,
            ..Biome::default()
        },
    ];
    // The shores' (`crate::shores::shore_presets`): from the shores' table.
    out.extend(crate::shores::shore_presets());
    out
}

/// The built-in biomes, then every preset below `root` (`.wce` files) by folder and name; ones that don't read are left out.
#[must_use]
pub fn scan_presets(root: &Path) -> Vec<Biome> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for path in read.flatten().map(|e| e.path()) {
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "wce")
                && let Ok(b) = Biome::load(&path, root)
            {
                out.push(b);
            }
        }
    }

    out.sort_by_cached_key(|b| (b.folder.to_lowercase(), b.name.to_lowercase()));
    let mut all = builtin().into_iter().map(|b| Biome { folder: BUILTIN_FOLDER.to_owned(), ..b }).collect::<Vec<_>>();
    all.extend(out);
    all
}

pub use crate::scatter::{boundary_distance, inside};

/// What an area holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Items {
    pub trees: Vec<Placed>,
    pub bushes: Vec<Placed>,
    pub undergrowth: Vec<Placed>,
    pub rocks: Vec<Placed>,
}

impl Biome {
    /// What it says of its rocks and the plants round them.
    fn rock_settings<'a>(&self, sets: &'a Resolved) -> crate::rock_plants::Settings<'a> {
        crate::rock_plants::Settings {
            share: self.rock_plants,
            sink: self.rock_sink,
            bases: &sets.bases,
            plants: &sets.undergrowth,
            plant_size: self.undergrowth_scale,
        }
    }

    /// How far around a block of a painted area what it holds depends on, metres: a tree there is one that found room among those before
    /// it, which hardly ever matters past a few spacings; a plant by a rock, one that may have come from the far side of `rock_plants`' reach.
    #[must_use]
    pub fn block_margin(&self, sets: &Resolved) -> f32 {
        let of = |l: &Layer| match &l.place {
            Place::Grid(g) => (4.0 * g.spacing).max(g.clear_of.as_ref().map_or(0.0, |c| c.1)),
            Place::Edge(_) => 0.0,
        };
        let laid = self.standard_layers().iter().map(of).fold(0.0, f32::max).min(16.0);
        if self.rock_plants <= 0.0 || sets.bases.is_empty() {
            return laid;
        }

        // The plant from within the reach of a base, and that rock or a nearer one from as far again.
        let rock =
            sets.bases.values().map(crate::rock_plants::RockShape::radius).fold(0.0, f32::max) * self.rock_scale.0.max(self.rock_scale.1);
        laid.max(2.0 * crate::rock_plants::REACH + 1.0 + rock)
    }

    /// Its trees, bushes, undergrowth and rocks as layers (`crate::layers`), each drawing on its own: the trees sparser and smaller
    /// through the edge band and `tree_spacing` apart, the bushes denser there and `bush_spacing` apart, the undergrowth denser there, both
    /// off the trees' trunks, the rocks even, 2 m apart and
    /// `rock_scale` in size.
    #[must_use]
    pub fn standard_layers(&self) -> Vec<Layer> {
        let grid = |salt: u64, density: f32, band: Option<Band>, spacing: f32, size: (f32, f32), clear_of: Option<(String, f32)>| Grid {
            salt,
            draw: Draw::Low,
            density,
            by_amount: false,
            edge: Span::under(0.0),
            depth: Span::ANY,
            over: Span::ANY,
            clump: None,
            thin: None,
            band,
            spacing,
            pick: Pick::Weighted(Num::E),
            size: Size { base: size.0, spread: size.1 - size.0, num: Num::F },
            yaw: Num::G,
            stand: Stand::Ground(0.0),
            blocked_takes: false,
            off_ford_banks: false,
            clear_of,
            slope: None,
        };
        let edge = self.edge.max(0.0);
        let layer = |name: &str, kind: Kind, g: Grid| Layer {
            name: name.to_owned(),
            bucket: name.to_owned(),
            kind,
            group: Group::None,
            keys: match name {
                "trees" => self.trees.clone(),
                "bushes" => self.bushes.clone(),
                "undergrowth" => self.undergrowth.clone(),
                _ => self.rocks.clone(),
            },
            place: Place::Grid(g),
        };
        vec![
            layer(
                "trees",
                Kind::Vegetation,
                grid(
                    TREES_SALT,
                    self.tree_density,
                    Some(Band { width: edge, density: self.edge_tree_density.clamp(0.0, 1.0), scale: self.edge_tree_scale.max(0.05) }),
                    self.tree_spacing,
                    self.tree_scale,
                    None,
                ),
            ),
            layer(
                "bushes",
                Kind::Vegetation,
                grid(
                    BUSHES_SALT,
                    self.bush_density,
                    Some(Band { width: edge, density: self.edge_bushes.max(0.0), scale: 1.0 }),
                    self.bush_spacing,
                    self.bush_scale,
                    Some(("trees".to_owned(), 0.8)),
                ),
            ),
            layer(
                "undergrowth",
                Kind::Vegetation,
                grid(
                    UNDERGROWTH_SALT,
                    self.undergrowth_density,
                    Some(Band { width: edge, density: self.edge_undergrowth.max(0.0), scale: 1.0 }),
                    0.0,
                    self.undergrowth_scale,
                    Some(("trees".to_owned(), 0.8)),
                ),
            ),
            layer("rocks", Kind::Building, grid(ROCKS_SALT, self.rock_density, None, 2.0, self.rock_scale, None)),
        ]
    }
}

/// The standard layers' salts.
const TREES_SALT: u64 = 0x7472_6565_0000_0001;
const BUSHES_SALT: u64 = 0x6275_7368_0000_0004;
const UNDERGROWTH_SALT: u64 = 0x756e_6465_0000_0002;
const ROCKS_SALT: u64 = 0x726f_636b_0000_0003;

/// An area's trees, bushes, undergrowth and rocks (metres; `height` the ground there): its biome's standard layers over it
/// ([`Biome::standard_layers`]), none where `keep_off(x, z)` (a building, a road). The same seed gives the same result, and a place keeps
/// what it has when the area changes elsewhere.
pub fn generate(
    biome: &Biome,
    sets: &Resolved,
    poly: &[(f32, f32)],
    height: &dyn Fn(f32, f32) -> f32,
    keep_off: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Items {
    if poly.len() < 3 {
        return Items::default();
    }

    generate_over(biome, sets, &Area(poly), height, keep_off, seed)
}

/// [`generate`] over any region (a painted area: `biome_mask::Painted`).
pub fn generate_over(
    biome: &Biome,
    sets: &Resolved,
    region: &dyn crate::layers::Region,
    height: &dyn Fn(f32, f32) -> f32,
    keep_off: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Items {
    let mut out = Items::default();
    let layers = biome.standard_layers();
    let keys = [sets.trees.clone(), sets.bushes.clone(), sets.undergrowth.clone(), sets.rocks.clone()].map(Keys::of_set);
    let l = Lay { layers: &layers, keys: &keys, seed, height, blocked: keep_off, amounts: &|_| FULL, reach: 0.0, step: 4.0 };
    for item in lay(region, &Plain { outer: 0.0, inner: f32::NEG_INFINITY }, &l) {
        match item.bucket.as_str() {
            "trees" => out.trees.push(item.placed),
            "bushes" => out.bushes.push(item.placed),
            "undergrowth" => out.undergrowth.push(item.placed),
            _ => out.rocks.push(item.placed),
        }
    }

    let free = |x: f32, z: f32| region.here(x, z).edge < 0.0 && !keep_off(x, z);
    crate::rock_plants::gather(&mut out, &biome.rock_settings(sets), &free, height, seed);

    out
}

/// What a painted density holds in `rect`: the biome's layers over it, as many times as dense as it is painted, without the biome's edge
/// band. Something comes as its place gets dense enough and never goes or changes while it does not get thinner: its spacing, the rocks
/// it keeps out of and the base it gathers at are settled among all that can come ([`crate::layers::lay_painted`]).
fn generate_density(
    biome: &Biome,
    sets: &Resolved,
    mask: &crate::biome_mask::StrengthMask,
    rect: [f32; 4],
    height: &dyn Fn(f32, f32) -> f32,
    keep_off: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Items {
    use crate::biome_mask::MOST_DENSITY;
    use crate::rock_plants::{Fate, Gathering, grown_back};

    let mut layers = biome.standard_layers();
    for l in &mut layers {
        if let Place::Grid(g) = &mut l.place {
            g.band = None;
        }
    }

    let keys = [sets.trees.clone(), sets.bushes.clone(), sets.undergrowth.clone(), sets.rocks.clone()].map(Keys::of_set);
    let l = Lay { layers: &layers, keys: &keys, seed, height, blocked: keep_off, amounts: &|_| FULL, reach: 0.0, step: 4.0 };
    let m = biome.block_margin(sets);
    let around = [rect[0] - m, rect[1] - m, rect[2] + m, rect[3] + m];
    let (mut trees, mut bushes, mut undergrowth, mut rocks, mut there) = (vec![], vec![], vec![], vec![], vec![]);
    for (item, stands) in crate::layers::lay_painted(around, &|x, z| mask.at(x, z), crate::biome_mask::MOST_DENSITY, &l) {
        match item.bucket.as_str() {
            "trees" => trees.push((item.placed, stands)),
            "bushes" => bushes.push((item.placed, stands)),
            "undergrowth" => undergrowth.push((item.placed, stands)),
            _ => {
                rocks.push(item.placed);
                there.push(stands);
            }
        }
    }

    let free = |x: f32, z: f32| !keep_off(x, z);
    let settings = biome.rock_settings(sets);
    let mut gathering = Gathering::new(&rocks, &settings, &free, seed);
    let mut grown = vec![];
    for list in [&mut trees, &mut bushes] {
        list.retain(|(t, stands)| *stands && gathering.as_ref().is_none_or(|g| g.tree(t.x, t.z)));
    }

    undergrowth.retain_mut(|(p, stands)| match gathering.as_mut().map_or(Fate::Stays, |g| g.plant(p.x, p.z)) {
        Fate::Stays => *stands,
        Fate::Goes => false,
        Fate::Moves { to, rock, leaves } => {
            // The room it leaves is for another, which comes as the place gets denser.
            if leaves && *stands && grown_back(p, mask.at(p.x, p.z) / MOST_DENSITY, seed) {
                grown.extend(settings.replacement(p, seed));
            }

            // One that gathers at a rock comes with it.
            if !*stands || !there[rock] || mask.at(to.0, to.1) <= 0.0 {
                return false;
            }

            (p.x, p.z) = to;
            p.y = height(to.0, to.1);
            true
        }
    });
    let plain = |l: Vec<(Placed, bool)>| l.into_iter().map(|p| p.0).collect::<Vec<_>>();
    let mut there = there.into_iter();
    rocks.retain(|_| there.next() == Some(true));
    crate::rock_plants::sink(&mut rocks, biome.rock_sink, &sets.bases, seed);
    let mut undergrowth = plain(undergrowth);
    undergrowth.append(&mut grown);
    Items { trees: plain(trees), bushes: plain(bushes), undergrowth, rocks }
}

/// What a painted area holds: `block` of it ([`StrengthMask::blocks`]) or all of it. A block's contents are those the whole has there, but
/// for a tree now and then at its rim.
///
/// [`StrengthMask::blocks`]: crate::biome_mask::StrengthMask::blocks
pub fn generate_painted(
    biome: &Biome,
    sets: &Resolved,
    mask: &crate::biome_mask::StrengthMask,
    block: Option<[i32; 2]>,
    height: &dyn Fn(f32, f32) -> f32,
    keep_off: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Items {
    let rect = block.map(crate::biome_mask::StrengthMask::block_rect);
    let m = biome.block_margin(sets);
    let mut out = if mask.is_density() {
        let Some(all) = mask.bounds() else { return Items::default() };
        generate_density(biome, sets, mask, rect.unwrap_or(all), height, keep_off, seed)
    } else {
        let within = rect.map(|r| [r[0] - m, r[1] - m, r[2] + m, r[3] + m]);
        generate_over(biome, sets, &crate::biome_mask::Painted { mask, edge: biome.edge, within }, height, keep_off, seed)
    };
    if let Some(r) = rect {
        for list in [&mut out.trees, &mut out.bushes, &mut out.undergrowth, &mut out.rocks] {
            list.retain(|p| p.x >= r[0] && p.z >= r[1] && p.x < r[2] && p.z < r[3]);
        }
    }

    out
}

/// A polygon's area (square metres), whichever way round.
#[must_use]
pub fn polygon_area(poly: &[(f32, f32)]) -> f32 {
    let n = poly.len();
    ((0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum::<f32>() * 0.5).abs()
}

/// A simple polygon (no holes, not crossing itself; either winding) as triangles of its points, by ear clipping. Fewer than three
/// points: none.
#[must_use]
pub fn triangulate(poly: &[(f32, f32)]) -> Vec<[usize; 3]> {
    let n = poly.len();
    if n < 3 {
        return vec![];
    }

    // Counter-clockwise (x right, z up): an ear's corner turns left.
    let signed = (0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum::<f32>();
    let mut idx: Vec<usize> = if signed >= 0.0 { (0..n).collect() } else { (0..n).rev().collect() };
    let cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let inside = |p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
    };

    let mut out = Vec::with_capacity(n - 2);
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let ear = (0..m).find(|&k| {
            let (a, b, c) = (poly[idx[(k + m - 1) % m]], poly[idx[k]], poly[idx[(k + 1) % m]]);
            cross(a, b, c) > 0.0
                && idx.iter().enumerate().all(|(j, &q)| j == k || j == (k + m - 1) % m || j == (k + 1) % m || !inside(poly[q], a, b, c))
        });

        // None left (a degenerate outline): its corners as a fan, rather than nothing.
        let k = ear.unwrap_or(1);
        out.push([idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]]);
        idx.remove(k);
    }

    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }

    out
}

/// The cells an area touched up by a brush stroke fills ([`stroke_outline`]'s grid, holes and small pieces kept): what a stroke under way
/// shows. None when nothing is.
#[must_use]
pub fn stroke_cells(area: &[(f32, f32)], dabs: &[(f32, f32)], radius: f32, erase: bool, cell: f32) -> Option<StrokeCells> {
    let cell = cell.max(0.1);
    let (mut x0, mut x1, mut z0, mut z1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for &(x, z) in area {
        (x0, x1, z0, z1) = (x0.min(x), x1.max(x), z0.min(z), z1.max(z));
    }

    if !erase {
        for &(x, z) in dabs {
            (x0, x1, z0, z1) = (x0.min(x - radius), x1.max(x + radius), z0.min(z - radius), z1.max(z + radius));
        }
    }

    if !x0.is_finite() {
        return None;
    }

    // A cell of margin all round, so that every outline closes inside the grid.
    let (ox, oz) = (x0 - 2.0 * cell, z0 - 2.0 * cell);
    let nx = (((x1 - ox) / cell).ceil() as usize + 2).min(4096);
    let nz = (((z1 - oz) / cell).ceil() as usize + 2).min(4096);
    let centre = |i: usize, j: usize| (ox + (i as f32 + 0.5) * cell, oz + (j as f32 + 0.5) * cell);
    let mut filled = vec![false; nx * nz];
    if area.len() >= 3 {
        for j in 0..nz {
            for i in 0..nx {
                let (x, z) = centre(i, j);
                filled[j * nx + i] = inside(area, x, z);
            }
        }
    }

    for &(dx, dz) in dabs {
        let (i0, i1) =
            (((dx - radius - ox) / cell).floor().max(0.0) as usize, (((dx + radius - ox) / cell).ceil().max(0.0) as usize).min(nx));
        let (j0, j1) =
            (((dz - radius - oz) / cell).floor().max(0.0) as usize, (((dz + radius - oz) / cell).ceil().max(0.0) as usize).min(nz));
        for j in j0..j1 {
            for i in i0..i1 {
                let (x, z) = centre(i, j);
                if (x - dx).hypot(z - dz) <= radius {
                    filled[j * nx + i] = !erase;
                }
            }
        }
    }

    Some(StrokeCells { x0: ox, z0: oz, cell, nx, nz, filled })
}

/// A grid of cells over an area (row by row along +z, `x0`, `z0` its corner, `cell` metres a side), filled or not.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeCells {
    pub x0: f32,
    pub z0: f32,
    pub cell: f32,
    pub nx: usize,
    pub nz: usize,
    pub filled: Vec<bool>,
}

/// An area touched up by a brush stroke: the area's polygon (none: a new area) with circles of `radius` at `dabs` added (or taken away,
/// `erase`), on a grid of `cell` metres; the outlines of what is left, the largest first, simplified (no point off the cells' outline by
/// more than about a cell). Holes are left out (an area is one polygon), and so are pieces under four cells.
#[must_use]
pub fn stroke_outline(area: &[(f32, f32)], dabs: &[(f32, f32)], radius: f32, erase: bool, cell: f32) -> Vec<Vec<(f32, f32)>> {
    stroke_cells(area, dabs, radius, erase, cell).map_or_else(Vec::new, |c| cells_outline(&c))
}

/// The outlines of a grid's filled cells, as [`stroke_outline`]'s.
#[must_use]
pub fn cells_outline(cells: &StrokeCells) -> Vec<Vec<(f32, f32)>> {
    let &StrokeCells { x0: ox, z0: oz, cell, nx, nz, ref filled } = cells;

    // The cells' boundary as directed edges between grid corners, the filled cell on their left (counter-clockwise round a filled region
    // seen from above with x right and z up): outer outlines run counter-clockwise, holes clockwise.
    let at = |i: isize, j: isize| i >= 0 && j >= 0 && (i as usize) < nx && (j as usize) < nz && filled[j as usize * nx + i as usize];
    // In order: the same cells give the same outline, its first point too.
    let mut next: std::collections::BTreeMap<(isize, isize), Vec<(isize, isize)>> = std::collections::BTreeMap::new();
    for j in 0..nz as isize {
        for i in 0..nx as isize {
            if !at(i, j) {
                continue;
            }

            if !at(i, j - 1) {
                next.entry((i, j)).or_default().push((i + 1, j));
            }

            if !at(i + 1, j) {
                next.entry((i + 1, j)).or_default().push((i + 1, j + 1));
            }

            if !at(i, j + 1) {
                next.entry((i + 1, j + 1)).or_default().push((i, j + 1));
            }

            if !at(i - 1, j) {
                next.entry((i, j + 1)).or_default().push((i, j));
            }
        }
    }

    let mut loops = vec![];
    while let Some(&start) = next.keys().next() {
        let mut pts = vec![start];
        let mut cur = start;
        while let Some(outs) = next.get_mut(&cur) {
            let to = outs.pop().expect("an edge");
            if outs.is_empty() {
                next.remove(&cur);
            }

            cur = to;
            if cur == start {
                break;
            }

            pts.push(cur);
        }

        let world = pts.iter().map(|&(i, j)| (ox + i as f32 * cell, oz + j as f32 * cell)).collect::<Vec<_>>();
        let signed = signed_area(&world);
        if signed > 4.0 * cell * cell {
            loops.push((signed, simplify(&world, cell * 1.2)));
        }
    }

    loops.sort_by(|a, b| b.0.total_cmp(&a.0));
    loops.into_iter().map(|(_, l)| l).filter(|l| l.len() >= 3).collect()
}

/// A polygon's area, counter-clockwise (x right, z up) positive.
fn signed_area(poly: &[(f32, f32)]) -> f32 {
    let n = poly.len();
    (0..n).map(|i| poly[i].0 * poly[(i + 1) % n].1 - poly[(i + 1) % n].0 * poly[i].1).sum::<f32>() * 0.5
}

/// A closed outline simplified (Douglas and Peucker, from its two farthest points): no point of the original further than `tolerance`.
fn simplify(poly: &[(f32, f32)], tolerance: f32) -> Vec<(f32, f32)> {
    fn dp(pts: &[(f32, f32)], tol: f32, out: &mut Vec<(f32, f32)>) {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        let (dx, dz) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dz).max(1e-6);
        let (far, d) = pts[1..pts.len() - 1]
            .iter()
            .enumerate()
            .map(|(k, p)| (k + 1, ((p.0 - a.0) * dz - (p.1 - a.1) * dx).abs() / len))
            .fold((0, 0.0f32), |m, c| if c.1 > m.1 { c } else { m });
        if d > tol {
            dp(&pts[..=far], tol, out);
            dp(&pts[far..], tol, out);
        } else {
            out.push(a);
        }
    }

    if poly.len() < 4 {
        return poly.to_vec();
    }

    let far = (1..poly.len())
        .max_by(|&i, &j| {
            let d = |k: usize| (poly[k].0 - poly[0].0).hypot(poly[k].1 - poly[0].1);
            d(i).total_cmp(&d(j))
        })
        .unwrap_or(poly.len() / 2);
    let mut out = vec![];
    dp(&poly[..=far], tolerance, &mut out);
    let mut back = poly[far..].to_vec();
    back.push(poly[0]);
    dp(&back, tolerance, &mut out);
    out
}

/// The trees of a set by keys, each once (for tests and the caller's convenience).
#[must_use]
pub fn set_of(keys: &[&str]) -> VegetationSet {
    VegetationSet {
        entries: keys.iter().map(|k| SetEntry { key: (*k).to_owned(), weight: 1.0, scale: None }).collect(),
        ..VegetationSet::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_concave_outline_as_triangles() {
        // An L: its area is the triangles', whichever way it winds.
        let l = [(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (1.0, 1.0), (1.0, 3.0), (0.0, 3.0)];
        let area = |poly: &[(f32, f32)]| {
            triangulate(poly)
                .iter()
                .map(|t| {
                    let (a, b, c) = (poly[t[0]], poly[t[1]], poly[t[2]]);
                    ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).abs() * 0.5
                })
                .sum::<f32>()
        };
        assert_eq!(triangulate(&l).len(), 4);
        assert!((area(&l) - 6.0).abs() < 1e-5);
        let reversed = l.iter().rev().copied().collect::<Vec<_>>();
        assert!((area(&reversed) - 6.0).abs() < 1e-5);
        assert!(triangulate(&l[..2]).is_empty());
    }

    fn square(side: f32) -> Vec<(f32, f32)> {
        vec![(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)]
    }

    fn resolved() -> Resolved {
        Resolved {
            trees: set_of(&["oak.oak_g", "beech.beech_e"]),
            bushes: VegetationSet::default(),
            undergrowth: set_of(&["shrubs.shrub_rosec"]),
            rocks: set_of(&["gaul_rock_01"]),
            bases: crate::rock_plants::Bases::default(),
        }
    }

    fn wood() -> Biome {
        Biome { tree_density: 1.0 / 30.0, undergrowth_density: 1.0 / 10.0, rock_density: 1.0 / 300.0, edge: 15.0, ..Biome::default() }
    }

    #[test]
    fn everything_inside_and_on_the_ground() {
        let tri = vec![(0.0, 0.0), (100.0, 0.0), (0.0, 100.0)];
        let items = generate(&wood(), &resolved(), &tri, &|x, _| x * 0.1, &|_, _| false, 3);
        assert!(!items.trees.is_empty() && !items.undergrowth.is_empty() && !items.rocks.is_empty());
        for p in items.trees.iter().chain(&items.undergrowth).chain(&items.rocks) {
            assert!(inside(&tri, p.x, p.z), "{p:?} outside");
            assert!((p.y - p.x * 0.1).abs() < 1e-4);
        }

        assert!(items.rocks.iter().all(|r| r.scale == 1.0), "rocks at scale 1 by default");
    }

    #[test]
    fn rocks_take_the_biomes_sizes_and_the_same_places() {
        let tri = vec![(0.0, 0.0), (100.0, 0.0), (0.0, 100.0)];
        let plain = generate(&wood(), &resolved(), &tri, &|_, _| 0.0, &|_, _| false, 3).rocks;
        let sized = Biome { rock_scale: (0.8, 1.5), rock_sink: (0.1, 0.5), ..wood() };
        let rocks = generate(&sized, &resolved(), &tri, &|_, _| 0.0, &|_, _| false, 3).rocks;
        assert_eq!(rocks.len(), plain.len());
        assert!(rocks.iter().zip(&plain).all(|(a, b)| (a.x, a.z, a.yaw) == (b.x, b.z, b.yaw)), "only their size changes");
        assert!(rocks.iter().all(|r| (0.8..=1.5).contains(&r.scale)));
        assert!(rocks.iter().any(|r| r.scale != rocks[0].scale), "sizes vary");

        let back = parse(sized.element_text("").as_bytes()).unwrap().remove(0);
        assert_eq!((back.rock_scale, back.rock_sink), ((0.8, 1.5), (0.1, 0.5)));
        assert!(!wood().element_text("").contains("rock_sink"), "not written at 0");
        assert!(!wood().element_text("").contains("rock_scale"), "not written at 1");
    }

    #[test]
    fn the_edge_band_has_smaller_sparser_trees_and_denser_undergrowth() {
        let poly = square(200.0);
        let b = Biome { edge: 30.0, ..wood() };
        let items = generate(&b, &resolved(), &poly, &|_, _| 0.0, &|_, _| false, 9);
        let band = |p: &Placed| boundary_distance(&poly, p.x, p.z) < 10.0;
        let (edge_area, inner_area) = (200.0f32 * 200.0 - 180.0 * 180.0, 140.0f32 * 140.0);
        let core = |p: &Placed| boundary_distance(&poly, p.x, p.z) >= 30.0;
        let per = |items: &[Placed], f: &dyn Fn(&Placed) -> bool, area: f32| items.iter().filter(|p| f(p)).count() as f32 / area;
        assert!(per(&items.trees, &band, edge_area) < 0.8 * per(&items.trees, &core, inner_area), "sparser trees at the edge");
        assert!(per(&items.undergrowth, &band, edge_area) > 1.2 * per(&items.undergrowth, &core, inner_area), "denser undergrowth there");
        let mean = |f: &dyn Fn(&Placed) -> bool| {
            let v = items.trees.iter().filter(|p| f(p)).map(|p| p.scale).collect::<Vec<_>>();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        assert!(mean(&band) < 0.9 * mean(&core), "smaller trees at the edge");
    }

    #[test]
    fn bushes_are_a_sort_of_their_own() {
        let poly = square(80.0);
        let sets = Resolved { bushes: set_of(&["shrubs.shrub_roseb"]), ..resolved() };
        let lay = |b: &Biome| generate(b, &sets, &poly, &|_, _| 0.0, &|_, _| false, 3);
        let b = Biome { bush_density: 1.0 / 4.0, bush_spacing: 2.0, ..wood() };
        let items = lay(&b);
        assert!(items.bushes.len() > 300, "{}", items.bushes.len());
        for (i, a) in items.bushes.iter().enumerate() {
            assert!(items.bushes[i + 1..].iter().all(|c| (a.x - c.x).hypot(a.z - c.z) >= 2.0 - 1e-4), "their own spacing");
            assert!(items.trees.iter().all(|t| (a.x - t.x).hypot(a.z - t.z) >= 0.8), "off the trunks");
        }

        assert!(items.bushes.iter().any(|a| items.trees.iter().any(|t| (a.x - t.x).hypot(a.z - t.z) < 2.5)), "and under the crowns");

        // Each sort's density is its own.
        let none = lay(&Biome { bush_density: 0.0, ..b.clone() });
        assert!(none.bushes.is_empty());
        assert_eq!((&none.trees, &none.undergrowth, &none.rocks), (&items.trees, &items.undergrowth, &items.rocks));

        // Written when a biome has them, and one from before reads as one without.
        let b = Biome { bushes: Props::keys("shrubs.shrub_roseb"), ..b };
        assert_eq!(parse(b.element_text("").as_bytes()).unwrap().remove(0), b);
        assert!(!wood().element_text("").contains("bush"), "{}", wood().element_text(""));
    }

    #[test]
    fn trees_keep_their_spacing_and_off_what_they_are_told() {
        let poly = square(80.0);
        let b = Biome { tree_density: 1.0 / 5.0, tree_spacing: 4.0, ..wood() };
        let items = generate(&b, &resolved(), &poly, &|_, _| 0.0, &|x, _| x < 20.0, 1);
        for (i, a) in items.trees.iter().enumerate() {
            assert!(a.x >= 20.0, "kept off");
            for c in &items.trees[i + 1..] {
                assert!((a.x - c.x).hypot(a.z - c.z) >= 4.0 - 1e-4);
            }
        }

        assert_eq!(generate(&b, &resolved(), &poly, &|_, _| 0.0, &|x, _| x < 20.0, 1), items, "the same seed, the same result");
        assert_ne!(generate(&b, &resolved(), &poly, &|_, _| 0.0, &|x, _| x < 20.0, 2), items);
    }

    #[test]
    fn biomes_read_back_from_their_text() {
        let mut all = builtin();
        all[0].rocks = Props { set: "my rocks".to_owned(), keys: vec![] };
        all[1].rules.push(Rule { name: "second".to_owned(), group: "rock".to_owned(), ..Rule::default() });
        let back = parse(&text(&all)).unwrap();
        assert_eq!(back, all);

        let dir = tempfile::tempdir().unwrap();
        let root = presets_root(dir.path());
        let mut p = all[1].clone();
        p.name = "dark pines".to_owned();
        p.path = Some(root.join("north").join("dark pines.wce"));
        p.save().unwrap();
        let listed = scan_presets(&root);
        assert_eq!(listed.len(), builtin().len() + 1);
        assert_eq!(listed.last().unwrap(), &Biome { folder: "north".to_owned(), ..p });
        assert!(listed[0].folder == BUILTIN_FOLDER && listed[0].save().is_err());
    }

    #[test]
    fn a_stroke_grows_shrinks_and_splits_an_area() {
        let sq = square(20.0);
        // A new area from a stroke: a blob round the dabs, about their circles' area.
        let blob = stroke_outline(&[], &[(50.0, 50.0), (56.0, 50.0)], 5.0, false, 0.5);
        assert_eq!(blob.len(), 1);
        let a = polygon_area(&blob[0]);
        assert!((125.0..145.0).contains(&a), "{a}: two circles of 78.5 m2 overlapping by 22");
        assert!(inside(&blob[0], 53.0, 50.0) && !inside(&blob[0], 53.0, 56.0));

        // Circles well apart are two pieces.
        assert_eq!(stroke_outline(&[], &[(50.0, 50.0), (70.0, 50.0)], 5.0, false, 1.0).len(), 2);

        // Grown: the square and a circle beyond its side.
        let grown = stroke_outline(&sq, &[(22.0, 10.0)], 4.0, false, 0.5);
        assert_eq!(grown.len(), 1);
        assert!(inside(&grown[0], 24.5, 10.0) && inside(&grown[0], 5.0, 5.0));

        // Cut through: two areas, the larger first.
        let line = (-5..=25).map(|z| (8.0, z as f32)).collect::<Vec<_>>();
        let cut = stroke_outline(&sq, &line, 2.0, true, 0.5);
        assert_eq!(cut.len(), 2, "{cut:?}");
        assert!(polygon_area(&cut[0]) > polygon_area(&cut[1]));
        assert!(inside(&cut[0], 15.0, 10.0) && inside(&cut[1], 2.0, 10.0));

        // A hole is no area: what is left is the outline without it.
        let holed = stroke_outline(&sq, &[(10.0, 10.0)], 3.0, true, 0.5);
        assert_eq!(holed.len(), 1);
        assert!(inside(&holed[0], 10.0, 10.0), "the hole is left out");

        // All taken away: nothing.
        assert!(stroke_outline(&sq, &[(10.0, 10.0)], 30.0, true, 1.0).is_empty());
        // A simplified square keeps about its corners.
        assert!(grown[0].len() < 60, "{}", grown[0].len());
    }

    #[test]
    fn a_tiles_coast_reads_back_beside_its_biomes() {
        let coast = Coast { seed: 42, stones: "thick".to_owned(), ..Coast::new("Rocky coast & co") };
        let file = text_with(&builtin()[..1], Some(&coast));
        assert_eq!(parse_coast(&file), Some(coast));
        assert_eq!(parse(&file).unwrap().len(), 1, "the biomes as they were");
        assert_eq!(parse_coast(&text(&builtin()[..1])), None);
    }

    #[test]
    fn a_shore_biome_reads_back_from_its_text_with_its_layers() {
        let presets = crate::shores::shore_presets();
        assert_eq!(presets.len(), 3 + crate::shores::COAST_PRESETS.len());
        for b in presets {
            let coast = crate::shores::COAST_PRESETS.contains(&b.name.as_str());
            assert!(b.shore && b.layers.len() >= if coast { 3 } else { 7 }, "{}", b.name);
            let back = parse(b.element_text("").as_bytes()).unwrap().remove(0);
            assert_eq!(back.layers, b.layers, "{}", b.name);
            assert_eq!(Biome { folder: String::new(), ..back }, Biome { folder: String::new(), ..b });
        }

        // A biome of no layers nor shore writes as it did.
        let wood = Biome { name: "w".into(), ..Biome::default() };
        let text = wood.element_text("");
        assert_eq!(parse(text.as_bytes()).unwrap().remove(0), wood);
        let was = parse(text.replace(" exclude_water=\"1\"", "").as_bytes()).unwrap().remove(0);
        assert!(!was.exclude_water && was.exclude_buildings && was.exclude_zones, "one from before stands where it stood");
        let all = Biome { exclude_water: false, exclude_buildings: false, exclude_zones: false, ..wood };
        assert_eq!(parse(all.element_text("").as_bytes()).unwrap().remove(0), all);
        assert!(!text.contains("shore=") && !text.contains("<layer"), "{text}");
    }

    #[test]
    fn a_shore_biomes_feature_sizes_read_back_and_are_left_out_at_1() {
        let b = crate::shores::shore_presets().remove(0);
        assert!(!b.element_text("").contains("_scale=\"1 1\""), "sizes of 1 are not written");
        let feature_sizes = crate::shores::FeatureSizes { rapids: (0.75, 1.5), end_rocks: (1.0, 2.0), ..Default::default() };
        let sized = Biome { feature_sizes, ..b };
        let text = sized.element_text("");
        assert!(text.contains("rapids_scale=\"0.75 1.5\"") && !text.contains("ford_stone_scale"), "{text}");
        assert_eq!(parse(text.as_bytes()).unwrap().remove(0).feature_sizes, feature_sizes);
    }

    #[test]
    fn props_resolve_by_set_or_keys() {
        let sets = vec![VegetationSet { name: "pines".to_owned(), ..set_of(&["pine.pine_h"]) }];
        assert_eq!(Props::parse("set:pines").resolve(&sets).entries[0].key, "pine.pine_h");
        assert_eq!(Props::parse("keys:a b").resolve(&sets).entries.len(), 2);
        assert!(Props::parse("set:gone").resolve(&sets).entries.is_empty());
        assert_eq!(Props::parse(&Props::keys("x y").text()), Props::keys("x y"));
    }
}
