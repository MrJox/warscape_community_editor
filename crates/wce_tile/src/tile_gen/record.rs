//! What a generated tile was made from (docs/plans/tile_generator.md, "Editor side"): its seed, its profile and how many times each stage
//! was rerolled, in `tile_gen.wce` beside `tile.wce` (TEd never sees it). The same record makes the same tile again.

use wce_formats::xml_doc::XmlDoc;

/// The record's file.
pub const FILE: &str = "tile_gen.wce";

const ROOT: &str = "wce_tile_gen";

/// A generated tile's record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub seed: u64,
    pub profile: String,

    /// The stages rerolled (by their id) and how many times: a stage's seed is drawn from the tile's, its id and this count.
    pub rerolls: Vec<(String, u32)>,
}

impl Record {
    #[must_use]
    pub fn new(seed: u64, profile: &str) -> Self {
        Self { seed, profile: profile.to_owned(), rerolls: vec![] }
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
    let mut out = format!(
        "<{ROOT} {}=\"{}\" seed=\"{}\" profile=\"{}\">\n",
        crate::project_files::WCE_VERSION_ATTR,
        crate::project_files::WCE_VERSION,
        r.seed,
        escape(&r.profile)
    );
    for (stage, n) in &r.rerolls {
        out += &format!("    <reroll stage=\"{}\" times=\"{n}\"/>\n", escape(stage));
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
    Ok(Record { seed, profile: doc.get(0, "profile").unwrap_or_default(), rerolls })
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
}
