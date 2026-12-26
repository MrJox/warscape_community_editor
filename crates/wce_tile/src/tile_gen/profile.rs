//! The tile generator's profiles (docs/plans/tile_generator.md, "The generator framework"): the app's `tables/<game>/tile_gen.toml` and
//! the mods' and the user's `tile_gen_*.toml` over it (`user_files`), a profile of the same name in place of the shipped one. A profile
//! says which tile sets it is for, how high their relief goes, and the stages in order with their settings.

use serde::Deserialize;

/// The profiles' file.
pub const FILE_NAME: &str = "tile_gen.toml";

/// The games' shipped files, built into the editor.
pub const BUILT_IN: crate::user_files::BuiltIn = &[("attila", include_str!("../../../../tables/attila/tile_gen.toml"))];

pub static PROFILES: crate::user_files::Registry<Profiles> = crate::user_files::Registry::new(FILE_NAME, BUILT_IN, parse_with);

/// Every profile, in the file's order (the first whose tile sets match a tile is its own).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Profiles {
    #[serde(rename = "profile", default)]
    pub profiles: Vec<Profile>,
}

/// How one family of tiles is generated.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,

    #[serde(default)]
    pub description: String,

    /// The tile sets it is for, by name (`*` for any run of letters: `*_plains*`).
    #[serde(default)]
    pub tile_sets: Vec<String>,

    /// How far the generated variation's heights span, from and to (the game's units, as an entry's `scale`).
    pub relief: (f64, f64),

    /// The stages, in the order they run.
    #[serde(rename = "stage", default)]
    pub stages: Vec<StageConfig>,
}

/// A stage of a profile: its kind (a registered stage's name), its name in the record (its kind, unless a profile has two of a kind),
/// and its settings (the kind's own keys).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct StageConfig {
    pub kind: String,

    #[serde(default)]
    pub id: String,

    #[serde(flatten)]
    pub params: toml::Table,
}

impl StageConfig {
    /// Its name in the record and in its layers' owner.
    #[must_use]
    pub fn id(&self) -> &str {
        if self.id.is_empty() { &self.kind } else { &self.id }
    }
}

impl Profiles {
    /// A profile by name.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    /// The first profile one of whose tile set patterns matches a tile set's name.
    #[must_use]
    pub fn for_tile_set(&self, tile_set: &str) -> Option<&Profile> {
        let set = tile_set.to_lowercase();
        self.profiles.iter().find(|p| p.tile_sets.iter().any(|pat| matches(&pat.to_lowercase(), &set)))
    }
}

/// Whether a name matches a pattern whose `*` stands for any run of letters (none included).
#[must_use]
pub fn matches(pattern: &str, name: &str) -> bool {
    let parts = pattern.split('*').collect::<Vec<_>>();
    if parts.len() == 1 {
        return pattern == name;
    }

    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !name.starts_with(first) || !name[first.len()..].ends_with(last) || name.len() < first.len() + last.len() {
        return false;
    }

    let mut rest = &name[first.len()..name.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }

    true
}

/// Reads the shipped file and the files over it (each profile replacing the one of its name, or added after the rest).
///
/// # Errors
///
/// A file is not TOML of profiles, or a profile is wrong (no stages, a relief range upside down).
pub fn parse_with(vanilla: &str, extras: &[crate::user_files::Extra]) -> Result<Profiles, String> {
    let mut all: Profiles = toml::from_str(vanilla).map_err(|e| format!("{FILE_NAME}: {e}"))?;
    for over in crate::user_files::read_extras::<Profiles>(extras)? {
        crate::user_files::replace_or_add(&mut all.profiles, over.profiles, |a, b| a.name == b.name);
    }

    for p in &all.profiles {
        if p.stages.is_empty() {
            return Err(format!("{FILE_NAME}: profile {} has no stages", p.name));
        }

        if !(p.relief.0 >= 0.0 && p.relief.1 >= p.relief.0) {
            return Err(format!("{FILE_NAME}: profile {}: relief {:?} is not a range from and to", p.name, p.relief));
        }
    }

    Ok(all)
}

/// Reads a game's profiles in the tables folder, those of the mods loaded (`mods`) too: the table from then on.
pub fn load(tables: &std::path::Path, game: &str, mods: &[String]) {
    PROFILES.load(tables, game, mods);
}

/// The profiles: the files' last read, else the built-in ones.
#[must_use]
pub fn profiles() -> &'static Profiles {
    PROFILES.get()
}

/// A stage's settings, read with defaults.
pub struct Params<'a>(pub &'a toml::Table);

impl Params<'_> {
    /// A number (an integer reads too).
    #[must_use]
    pub fn number(&self, key: &str, default: f64) -> f64 {
        self.0.get(key).and_then(as_number).unwrap_or(default)
    }

    /// A range from and to: `[from, to]`, or one number for both.
    #[must_use]
    pub fn range(&self, key: &str, default: (f64, f64)) -> (f64, f64) {
        match self.0.get(key) {
            Some(toml::Value::Array(a)) if a.len() == 2 => match (as_number(&a[0]), as_number(&a[1])) {
                (Some(x), Some(y)) => (x.min(y), x.max(y)),
                _ => default,
            },
            Some(v) => as_number(v).map_or(default, |x| (x, x)),
            None => default,
        }
    }
}

impl Params<'_> {
    /// Names: a list of strings (one string reads as a list of it), else none.
    #[must_use]
    pub fn names(&self, key: &str) -> Vec<String> {
        match self.0.get(key) {
            Some(toml::Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            Some(toml::Value::String(s)) => vec![s.clone()],
            _ => vec![],
        }
    }

    /// Weights by name: a table `{ name = weight, ... }` (in the names' order), else the defaults.
    #[must_use]
    pub fn weights(&self, key: &str, default: &[(&str, f64)]) -> Vec<(String, f64)> {
        match self.0.get(key) {
            Some(toml::Value::Table(t)) => t.iter().filter_map(|(k, v)| Some((k.clone(), as_number(v)?))).collect(),
            Some(toml::Value::String(one)) => vec![(one.clone(), 1.0)],
            _ => default.iter().map(|(k, w)| ((*k).to_owned(), *w)).collect(),
        }
    }
}

fn as_number(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Float(f) => Some(*f),
        toml::Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_profiles_read_and_match_their_tile_sets() {
        let p = PROFILES.shipped();
        assert!(!p.profiles.is_empty());
        assert_eq!(p.for_tile_set("attila_steppes_plains").map(|p| p.name.as_str()), Some("plains"));
        assert_eq!(p.for_tile_set("terrain_rugged_hills").map(|p| p.name.as_str()), Some("rugged"));
        assert_eq!(p.for_tile_set("gaul_rolling_hills").map(|p| p.name.as_str()), Some("rolling"));
        for profile in &p.profiles {
            assert!(profile.relief.1 < 134.0, "{}: under middle_men_port_a's span", profile.name);
        }
    }

    #[test]
    fn patterns_match_runs_of_letters() {
        assert!(matches("*plains*", "attila_steppes_plains"));
        assert!(matches("*_plains*", "attila_plains_forest"));
        assert!(!matches("*_plains*", "plains"));
        assert!(matches("gaul_*_hills", "gaul_rolling_hills"));
        assert!(!matches("gaul_*_hills", "gaul_hills_x"));
        assert!(matches("plains", "plains"));
        assert!(matches("*", ""));
        assert!(!matches("ab*ba", "aba"));
    }

    #[test]
    fn a_users_profile_replaces_the_shipped_one_of_its_name() {
        let over = "mod_key = \"\"\n[[profile]]\nname = \"plains\"\nrelief = [5, 8]\n[[profile.stage]]\nkind = \"relief\"\n";
        let p = parse_with(BUILT_IN[0].1, &[("tile_gen_mine.toml".to_owned(), over.to_owned())]).unwrap();
        assert_eq!(p.named("plains").unwrap().relief, (5.0, 8.0));
        assert_eq!(p.profiles.len(), PROFILES.shipped().profiles.len());
        let bad = "[[profile]]\nname = \"x\"\nrelief = [5, 8]\n";
        assert!(parse_with(bad, &[]).is_err(), "no stages");
        let params: toml::Table = toml::from_str("a = 3\nb = [4.0, 2]\nc = \"x\"\n").unwrap();
        let q = Params(&params);
        assert_eq!((q.number("a", 0.0), q.range("b", (0.0, 0.0)), q.range("a", (0.0, 0.0))), (3.0, (2.0, 4.0), (3.0, 3.0)));
        assert_eq!((q.number("c", 1.0), q.range("z", (1.0, 2.0))), (1.0, (1.0, 2.0)));
    }
}
