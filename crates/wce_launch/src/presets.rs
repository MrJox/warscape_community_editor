//! Army presets (docs/plans/launch_in_game_rework.md, decision 2): one army a file, `<projects>/armies/<game>/<name>.toml`, loaded
//! into any army of a launch configuration. Not tile prefabs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Army;

/// The file's version: a newer one is refused.
pub const VERSION: u32 = 1;

/// A saved army: its name (as the user typed it), the day it was saved (`YYYY-MM-DD`) and the army.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArmyPreset {
    pub version: u32,
    pub name: String,
    pub saved: String,
    pub army: Army,
}

impl ArmyPreset {
    pub fn new(name: &str, army: Army) -> Self {
        Self { version: VERSION, name: name.trim().to_owned(), saved: today(), army }
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|e| e.to_string())
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        let p: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if p.version > VERSION {
            return Err(format!("an army preset of version {} (this editor reads {VERSION})", p.version));
        }

        Ok(p)
    }

    /// Read from a file; None: there is none.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Self::from_toml(&t).map(Some).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }

        std::fs::write(path, self.to_toml()?).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// The folder of a game's presets.
pub fn presets_dir(projects: &Path, game: &str) -> PathBuf {
    projects.join("armies").join(game)
}

/// The file of a preset name: the name with the characters a file name can't hold (on any system) as `_`.
pub fn preset_path(dir: &Path, name: &str) -> PathBuf {
    let file: String =
        name.trim().chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')') { c } else { '_' }).collect();
    let file = file.trim_matches(['.', ' ']);
    dir.join(format!("{}.toml", if file.is_empty() { "army" } else { file }))
}

/// The presets in a folder, by name (case-insensitive); a file that can't be read is listed with its error.
pub fn list(dir: &Path) -> Vec<(PathBuf, Result<ArmyPreset, String>)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<(PathBuf, Result<ArmyPreset, String>)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml")))
        .map(|p| {
            let preset = ArmyPreset::load(&p).and_then(|x| x.ok_or_else(|| format!("{}: gone", p.display()))).map(|mut x| {
                if x.name.is_empty() {
                    x.name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                }
                x
            });
            (p, preset)
        })
        .collect();
    out.sort_by_key(|(p, x)| x.as_ref().map_or_else(|_| p.display().to_string(), |x| x.name.clone()).to_lowercase());
    out
}

/// Today's date (UTC), `YYYY-MM-DD`.
pub fn today() -> String {
    date_of(std::time::SystemTime::now())
}

/// A time's date (UTC), `YYYY-MM-DD`.
pub fn date_of(time: std::time::SystemTime) -> String {
    let days = time.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400) as i64;
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The proleptic Gregorian date of a day count from 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Unit;

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(11_016), (2000, 2, 29));
        assert_eq!(civil(20_798), (2026, 12, 11));
    }

    #[test]
    fn file_names_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("wce_presets_test_{}", std::process::id()));
        assert_eq!(preset_path(&dir, "Saxon raid: veterans?"), dir.join("Saxon raid_ veterans_.toml"));
        assert_eq!(preset_path(&dir, " .. "), dir.join("army.toml"));
        let army = Army { faction: "att_fact_saxones".to_owned(), units: vec![Unit::new("att_ger_saxon_warband"); 3], ..Army::default() };
        let p = ArmyPreset::new("Saxon raid", army);
        p.save(&preset_path(&dir, &p.name)).unwrap();
        std::fs::write(dir.join("broken.toml"), "version = \"x\"").unwrap();
        let found = list(&dir);
        assert_eq!(found.len(), 2);
        assert!(found[0].1.is_err(), "broken sorts first by its path");
        assert_eq!(found[1].1.as_ref().unwrap(), &p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
