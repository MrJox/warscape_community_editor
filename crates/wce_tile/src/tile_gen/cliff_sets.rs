//! The tile generator's cliff sets (docs/plans/tile_generator.md, "Cliff assets"): the app's `tables/<game>/cliffs.toml` and the mods'
//! and the user's `cliffs_*.toml` over it (`user_files`), a set of the same name in place of the shipped one, new ones first. A set
//! lists the cliff pieces (their tops and where their faces run), the free-standing pillars, the rock piles for a face's foot and the
//! rocks sunk into the ground round a cliff.

use serde::Deserialize;

/// The sets' file.
pub const FILE_NAME: &str = "cliffs.toml";

/// The games' shipped files, built into the editor.
pub const BUILT_IN: crate::user_files::BuiltIn = &[("attila", include_str!("../../../../tables/attila/cliffs.toml"))];

pub static SETS: crate::user_files::Registry<CliffSets> = crate::user_files::Registry::new(FILE_NAME, BUILT_IN, parse_with);

/// Every set, in order of preference.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct CliffSets {
    #[serde(rename = "set", default)]
    pub sets: Vec<CliffSet>,
}

/// One family of cliff pieces.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CliffSet {
    pub name: String,

    /// What a tile made with it needs to show in game (empty: the vanilla game).
    #[serde(default)]
    pub needs: String,

    pub faces: Vec<FacePiece>,

    /// Low mounds for a face's foot (never a face: a step's ground is steeper than they are).
    #[serde(default)]
    pub bases: Vec<FacePiece>,

    #[serde(default)]
    pub pillars: Vec<String>,

    #[serde(default)]
    pub piles: Vec<String>,

    #[serde(default)]
    pub rocks: Vec<String>,
}

/// A cliff piece: its building key, how high its top stands over its origin, and where its rock face runs across it (from its foot to
/// its top's edge, local z; its face towards -z). The game's units.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FacePiece {
    pub key: String,
    pub top: f64,
    #[serde(default)]
    pub foot: f64,
    pub face: (f64, f64),
}

impl FacePiece {
    /// How high its face is, from its foot to its top's edge.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.top - self.foot
    }
}

impl CliffSets {
    /// A set by name.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&CliffSet> {
        self.sets.iter().find(|s| s.name == name)
    }

    /// The set to lay, with only the pieces `known` has: of those named in `prefer` (all when empty, in the file's order), the first
    /// `known` has a face piece of; when it has none of any (no building list), the first that needs nothing (else the first) whole.
    #[must_use]
    pub fn pick(&self, prefer: &[String], known: &dyn Fn(&str) -> bool) -> Option<CliffSet> {
        let sets =
            if prefer.is_empty() { self.sets.iter().collect::<Vec<_>>() } else { prefer.iter().filter_map(|n| self.named(n)).collect() };

        let keep = |keys: &[String]| keys.iter().filter(|k| known(k)).cloned().collect::<Vec<_>>();
        if let Some(s) = sets.iter().find(|s| s.faces.iter().any(|f| known(&f.key))) {
            return Some(CliffSet {
                name: s.name.clone(),
                needs: s.needs.clone(),
                faces: s.faces.iter().filter(|f| known(&f.key)).cloned().collect(),
                bases: s.bases.iter().filter(|f| known(&f.key)).cloned().collect(),
                pillars: keep(&s.pillars),
                piles: keep(&s.piles),
                rocks: keep(&s.rocks),
            });
        }

        sets.iter().find(|s| s.needs.trim().is_empty()).or_else(|| sets.first()).map(|s| (*s).clone())
    }
}

impl CliffSet {
    /// The highest of its pieces' faces.
    #[must_use]
    pub fn highest(&self) -> f64 {
        self.faces.iter().map(FacePiece::height).fold(0.0, f64::max)
    }
}

/// Reads the shipped file and the files over it (each set replacing the one of its name, or put before the rest).
///
/// # Errors
///
/// A file is not TOML of sets, or a set has no face pieces, a piece's top is not over 0 or its face runs backwards.
pub fn parse_with(vanilla: &str, extras: &[crate::user_files::Extra]) -> Result<CliffSets, String> {
    let mut all: CliffSets = toml::from_str(vanilla).map_err(|e| format!("{FILE_NAME}: {e}"))?;
    for over in crate::user_files::read_extras::<CliffSets>(extras)? {
        let mut new = vec![];
        for set in over.sets {
            match all.sets.iter_mut().find(|s| s.name == set.name) {
                Some(s) => *s = set,
                None => new.push(set),
            }
        }

        new.append(&mut all.sets);
        all.sets = new;
    }

    for s in &all.sets {
        if s.faces.is_empty() {
            return Err(format!("{FILE_NAME}: set {} has no faces", s.name));
        }

        for f in s.faces.iter().chain(&s.bases) {
            if f.key.trim().is_empty() || f.height() <= 0.0 || f.face.1 < f.face.0 {
                return Err(format!("{FILE_NAME}: set {}: piece {:?} (top {}, face {:?})", s.name, f.key, f.top, f.face));
            }
        }
    }

    Ok(all)
}

/// Reads a game's cliff sets in the tables folder, those of the mods loaded (`mods`) too: the table from then on.
pub fn load(tables: &std::path::Path, game: &str, mods: &[String]) {
    SETS.load(tables, game, mods);
}

/// The sets: the files' last read, else the built-in ones.
#[must_use]
pub fn sets() -> &'static CliffSets {
    SETS.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_sets_read_and_the_first_known_one_is_picked() {
        let sets = SETS.shipped();
        assert_eq!(sets.sets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["vik", "vanilla", "vanilla_mud"]);
        assert!(sets.named("vik").unwrap().highest() >= 36.0);

        // No building list: the first needing nothing; one with vik's pieces: vik; a profile's own order.
        assert_eq!(sets.pick(&[], &|_| false).unwrap().name, "vanilla");
        assert_eq!(sets.pick(&[], &|k| k.starts_with("vik_") || k.starts_with("attila_")).unwrap().name, "vik");
        assert_eq!(sets.pick(&["vanilla_mud".to_owned()], &|_| true).unwrap().name, "vanilla_mud");

        // A pack with a few of a set's pieces: that set, with those; with its bases but none of its faces (TDD 1.2): not it.
        let some = sets.pick(&[], &|k| k == "vik_cliff_med_01" || k == "vik_cliff_base_01" || k == "vik_embedded_rocks_01").unwrap();
        let counts = (some.name.as_str(), some.faces.len(), some.bases.len(), some.rocks.len(), some.piles.len());
        assert_eq!(counts, ("vik", 1, 1, 1, 0));
        assert_eq!(sets.pick(&[], &|k| k.starts_with("vik_cliff_base_") || k.starts_with("attila_")).unwrap().name, "vanilla");

        let extra = ("over".to_owned(), "[[set]]\nname = \"mine\"\nfaces = [{ key = \"a\", top = 5, face = [0, 2] }]\n".to_owned());
        let with = parse_with(BUILT_IN[0].1, &[extra]).unwrap();
        assert_eq!(with.sets[0].name, "mine");
        let bad = ("bad".to_owned(), "[[set]]\nname = \"vik\"\nfaces = []\n".to_owned());
        assert!(parse_with(BUILT_IN[0].1, &[bad]).is_err());
    }
}
