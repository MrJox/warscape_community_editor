//! What a generated tile was made from (docs/plans/tile_generator.md, "Editor side"): its seed, its profile, how many times each stage
//! was rerolled and the settings set over the profile's (the Generate tile panel's knobs), in `tile_gen.wce` beside `tile.wce` (TEd never
//! sees it). The same record makes the same tile again.

use wce_formats::xml_doc::XmlDoc;

/// The record's file.
pub const FILE: &str = "tile_gen.wce";

const ROOT: &str = "wce_tile_gen";

/// A generated tile's record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub seed: u64,
    pub profile: String,

    /// The stages rerolled (by their id) and how many times: a stage's seed is drawn from the tile's, its id and this count.
    pub rerolls: Vec<(String, u32)>,

    /// The relief set (the game's units) in place of the profile's range, None: drawn from it by the seed.
    pub relief: Option<f64>,

    /// Settings set over the profile's: a stage (by its id), a key of its settings and the value in place of the profile's. A number in
    /// place of a range holds the stage at it; the seed's draws stay as they were, so the rest of the tile does not change with it.
    pub sets: Vec<(String, String, toml::Value)>,

    /// The kit's elements the generator took off the tile (a river it replaced and what lay by it), which taking the generator off
    /// puts back.
    pub stash: Vec<Stashed>,
}

/// A kit element the generator took off the tile: its text (as `TedScene::element_text` gives it), the name of the layer it was in,
/// and, for a river, its points (x, z, half its width in metres, its water in the height map's units: `claims::OldRiver`), which the
/// rivers stage still replaces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stashed {
    pub parent: String,
    pub text: String,
    pub river: Vec<[f64; 4]>,
}

impl Record {
    #[must_use]
    pub fn new(seed: u64, profile: &str) -> Self {
        Self { seed, profile: profile.to_owned(), ..Self::default() }
    }

    /// A setting set over the profile's.
    #[must_use]
    pub fn set_value(&self, stage: &str, key: &str) -> Option<&toml::Value> {
        self.sets.iter().find(|(s, k, _)| s == stage && k == key).map(|(_, _, v)| v)
    }

    /// Sets a stage's setting over the profile's (None: the profile's again).
    pub fn set(&mut self, stage: &str, key: &str, value: Option<toml::Value>) {
        let at = self.sets.iter().position(|(s, k, _)| s == stage && k == key);
        match (at, value) {
            (Some(i), Some(v)) => self.sets[i].2 = v,
            (None, Some(v)) => self.sets.push((stage.to_owned(), key.to_owned(), v)),
            (Some(i), None) => {
                self.sets.remove(i);
            }
            (None, None) => {}
        }
    }

    /// The profile with what the record sets over it.
    #[must_use]
    pub fn applied(&self, profile: &super::profile::Profile) -> super::profile::Profile {
        let mut p = profile.clone();
        if let Some(r) = self.relief {
            p.relief = (r, r);
        }

        for (stage, key, value) in &self.sets {
            if let Some(sc) = p.stages.iter_mut().find(|sc| sc.id() == stage) {
                sc.params.insert(key.clone(), value.clone());
            }
        }

        p
    }

    /// How many times a stage was rerolled.
    #[must_use]
    pub fn rerolls_of(&self, stage: &str) -> u32 {
        self.rerolls.iter().find(|(s, _)| s == stage).map_or(0, |(_, n)| *n)
    }

    /// One more reroll of a stage.
    pub fn reroll(&mut self, stage: &str) {
        match self.rerolls.iter_mut().find(|(s, _)| s == stage) {
            Some((_, n)) => *n += 1,
            None => self.rerolls.push((stage.to_owned(), 1)),
        }
    }

    /// A stage's seed: the tile's, the stage's id and its rerolls hashed together, so that rerolling one stage leaves the others'.
    #[must_use]
    pub fn stage_seed(&self, stage: &str) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in stage.bytes().chain(self.rerolls_of(stage).to_le_bytes()).chain(self.seed.to_le_bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }

        super::noise::Rng::new(h).next_u64()
    }
}

/// A record's text.
#[must_use]
pub fn text(r: &Record) -> Vec<u8> {
    let relief = r.relief.map(|v| format!(" relief=\"{v}\"")).unwrap_or_default();
    let mut out = format!(
        "<{ROOT} {}=\"{}\" seed=\"{}\" profile=\"{}\"{relief}>\n",
        crate::project_files::WCE_VERSION_ATTR,
        crate::project_files::WCE_VERSION,
        r.seed,
        escape(&r.profile)
    );
    for (stage, n) in &r.rerolls {
        out += &format!("    <reroll stage=\"{}\" times=\"{n}\"/>\n", escape(stage));
    }

    for (stage, key, value) in &r.sets {
        out += &format!("    <set stage=\"{}\" key=\"{}\" value=\"{}\"/>\n", escape(stage), escape(key), escape(&value.to_string()));
    }

    for st in &r.stash {
        let river = st.river.iter().map(|p| format!("{} {} {} {}", p[0], p[1], p[2], p[3])).collect::<Vec<_>>().join(";");
        out += &format!("    <stashed parent=\"{}\" river=\"{river}\" text=\"{}\"/>\n", escape(&st.parent), escape(&st.text));
    }

    out += &format!("</{ROOT}>\n");
    out.into_bytes()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A record from its text.
///
/// # Errors
///
/// It is not XML, or not a record.
pub fn parse(bytes: &[u8]) -> Result<Record, String> {
    let doc = XmlDoc::parse(bytes.to_vec()).map_err(|e| e.to_string())?;
    let els = doc.elements();
    if els.first().is_none_or(|e| e.name != ROOT) {
        return Err("not a tile generator record".to_owned());
    }

    let seed = doc.get(0, "seed").and_then(|v| v.trim().parse().ok()).ok_or("a record with no seed")?;
    let rerolls = (0..els.len())
        .filter(|&e| els[e].name == "reroll")
        .filter_map(|e| Some((doc.get(e, "stage")?, doc.get(e, "times")?.trim().parse().ok()?)))
        .collect();
    let sets = (0..els.len())
        .filter(|&e| els[e].name == "set")
        .filter_map(|e| Some((doc.get(e, "stage")?, doc.get(e, "key")?, value_of(&doc.get(e, "value")?)?)))
        .collect();
    let relief = doc.get(0, "relief").and_then(|v| v.trim().parse().ok());
    let stash = (0..els.len())
        .filter(|&e| els[e].name == "stashed")
        .map(|e| Stashed {
            parent: doc.get(e, "parent").unwrap_or_default(),
            text: doc.get(e, "text").unwrap_or_default(),
            river: doc
                .get(e, "river")
                .unwrap_or_default()
                .split(';')
                .filter_map(|p| {
                    let v = p.split_whitespace().filter_map(|v| v.parse().ok()).collect::<Vec<f64>>();
                    (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
                })
                .collect(),
        })
        .collect();
    Ok(Record { seed, profile: doc.get(0, "profile").unwrap_or_default(), rerolls, relief, sets, stash })
}

/// A setting's value from its TOML text.
fn value_of(text: &str) -> Option<toml::Value> {
    toml::from_str::<toml::Table>(&format!("v = {text}")).ok()?.remove("v")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_and_a_reroll_changes_only_its_stages_seed() {
        let mut r = Record::new(42, "plains & co");
        let (relief, forests) = (r.stage_seed("relief"), r.stage_seed("forests"));
        assert_ne!(relief, forests);
        r.reroll("forests");
        assert_eq!(r.stage_seed("relief"), relief);
        assert_ne!(r.stage_seed("forests"), forests);
        r.reroll("forests");
        assert_eq!(r.rerolls_of("forests"), 2);
        assert_eq!(parse(&text(&r)).unwrap(), r);
        assert!(parse(b"<other/>").is_err());
        assert_ne!(Record::new(43, "plains").stage_seed("relief"), Record::new(42, "plains").stage_seed("relief"));
    }

    #[test]
    fn what_a_record_sets_reads_back_and_goes_over_the_profile() {
        let mut r = Record::new(7, "rugged");
        r.relief = Some(90.5);
        r.set("cliffs", "drop", Some(toml::Value::Float(30.0)));
        r.set("forests", "biomes", Some(toml::Value::Table(toml::Table::from_iter([("Pine \"x\" & co".to_owned(), 1.into())]))));
        r.set("cliffs", "runs", Some(2.into()));
        r.set("cliffs", "runs", None);
        r.stash.push(Stashed {
            parent: "Rivers & co".to_owned(),
            text: "<SplineRiverInstance name=\"a\">\r\n\t<x v='1'/>\r\n</SplineRiverInstance>".to_owned(),
            river: vec![[1.5, 2.0, 10.0, -6.25], [3.0, 4.0, 11.0, -6.0]],
        });
        r.stash.push(Stashed { parent: String::new(), text: "<BUILDING_INSTANCE/>".to_owned(), river: vec![] });
        assert_eq!(parse(&text(&r)).unwrap(), r);
        assert_eq!(r.set_value("cliffs", "drop"), Some(&toml::Value::Float(30.0)));
        assert!(r.set_value("cliffs", "runs").is_none());

        let profiles = crate::tile_gen::profile::PROFILES.shipped();
        let rugged = profiles.named("rugged").unwrap();
        let p = r.applied(rugged);
        assert_eq!(p.relief, (90.5, 90.5));
        let cliffs = p.stages.iter().find(|s| s.id() == "cliffs").unwrap();
        assert_eq!(cliffs.params.get("drop"), Some(&toml::Value::Float(30.0)));
        assert_eq!(cliffs.params.get("runs"), rugged.stages.iter().find(|s| s.id() == "cliffs").unwrap().params.get("runs"));
    }
}
