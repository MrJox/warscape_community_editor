//! BOB's `rules.bob` files, read for what they say about an asset: a kit's folders hold the settings its files were made with.
//!
//! A file holds `[Section]`s of `key = value` lines. The files from the kit's root down to the asset's folder apply in that order, and the
//! sections of one in theirs. `[Texture]` starts the asset's rules afresh, `[+Texture]` adds to them; `<Files> = pattern, pattern` limits a
//! section to some files. In a pattern `...` is any text, folders included, and `*` any text within a name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::names;

#[derive(Clone, Debug)]
struct Section {
    name: String,
    adds: bool,
    files: Vec<String>,
    values: Vec<(String, String)>,
}

/// The rules files that cover one file, the outermost first.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    file: PathBuf,
    sets: Vec<(PathBuf, Vec<Section>)>,
}

/// What a section says about the file, keys in lower case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values {
    /// A value and the folder of the rules file it is from.
    values: BTreeMap<String, (String, PathBuf)>,
}

impl Values {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(&key.to_ascii_lowercase()).map(|v| v.0.as_str())
    }

    pub fn on(&self, key: &str) -> bool {
        self.get(key).is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    }

    /// `TargetPath` with the folders between its rules file and the asset: where the asset's files go. One that ends in a folder called `_`
    /// is the folder above that, for all of them (the campaign kit's `RigidModels\campaign\prop\textures\_`).
    pub fn target(&self, file: &Path) -> Option<String> {
        let (target, base) = self.values.get("targetpath")?;
        if let Some(flat) = names::folder(target).strip_suffix("/_") {
            return Some(flat.to_owned());
        }

        let inner = file.parent()?.strip_prefix(base).ok()?;
        Some(names::folder(&names::join(&names::folder(target), &names::parts(inner).join("/"))))
    }
}

fn parse(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = vec![];
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            let (adds, name) = name.strip_prefix('+').map_or((false, name), |n| (true, n));
            out.push(Section { name: name.trim().to_owned(), adds, files: vec![], values: vec![] });
        } else if let (Some(section), Some((key, value))) = (out.last_mut(), line.split_once('=')) {
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            if key == "<files>" {
                section.files.extend(value.split(',').map(|p| p.trim().replace('\\', "/").to_ascii_lowercase()).filter(|p| !p.is_empty()));
            } else {
                section.values.push((key, value.to_owned()));
            }
        }
    }

    out
}

/// If a pattern of `<Files>` covers a file (both in lower case).
fn matches(pattern: &[u8], path: &[u8]) -> bool {
    // The last wildcard passed: the pattern after it, the text it has taken so far, and if it may take a `/`.
    let mut retry: Vec<(&[u8], &[u8], bool)> = vec![];
    let (mut p, mut t) = (pattern, path);
    loop {
        if let Some(rest) = p.strip_prefix(b"...") {
            retry.clear();
            retry.push((rest, t, true));
            p = rest;
        } else if let Some(rest) = p.strip_prefix(b"*") {
            // A later start for an earlier `*` leaves this one less to choose from, so only the last counts, after the last `...`.
            retry.retain(|r| r.2);
            retry.push((rest, t, false));
            p = rest;
        } else if p.is_empty() && t.is_empty() {
            return true;
        } else if !p.is_empty() && !t.is_empty() && p[0] == t[0] {
            (p, t) = (&p[1..], &t[1..]);
        } else {
            // The nearest wildcard that can take one character more does.
            loop {
                let Some((rest, text, folders)) = retry.last_mut() else { return false };
                if text.first().is_some_and(|&c| *folders || c != b'/') {
                    *text = &text[1..];
                    (p, t) = (*rest, *text);
                    break;
                }

                retry.pop();
            }
        }
    }
}

impl Rules {
    /// Reads the rules files above a file: up to the folder called `raw_data`, or to the root when there is none.
    pub fn covering(file: &Path) -> Self {
        let mut sets = vec![];
        for dir in file.ancestors().skip(1) {
            if let Ok(bytes) = std::fs::read(dir.join("rules.bob")) {
                sets.push((dir.to_path_buf(), parse(&String::from_utf8_lossy(&bytes))));
            }

            if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("raw_data")) {
                break;
            }
        }

        sets.reverse();
        Self { file: file.to_path_buf(), sets }
    }

    /// What the sections of a name say about the file; none when no such section covers it.
    pub fn section(&self, name: &str) -> Option<Values> {
        let mut out: Option<Values> = None;
        for (dir, sections) in &self.sets {
            let inner = self.file.strip_prefix(dir).map(names::parts).unwrap_or_default().join("/").to_ascii_lowercase();
            let rooted = format!("/{inner}");
            let covers = |s: &Section| {
                let covers = |p: &String| matches(p.as_bytes(), if p.starts_with("...") { &rooted } else { &inner }.as_bytes());
                s.name.eq_ignore_ascii_case(name) && (s.files.is_empty() || s.files.iter().any(covers))
            };
            for s in sections.iter().filter(|s| covers(s)) {
                if !s.adds {
                    out = None;
                }

                let values = s.values.iter().map(|(k, v)| (k.clone(), (v.clone(), dir.clone())));
                out.get_or_insert_default().values.extend(values);
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let m = |p: &str, t: &str| matches(p.as_bytes(), t.as_bytes());
        assert!(m("..._mask1.*", "/man/helmets/a_mask1.tga"));
        assert!(!m("..._mask1.*", "/man/helmets/a_mask1_b.tga/x"));
        assert!(m("...*level*...", "/tex/a_level.tga"));
        assert!(m("....cs2", "/a.cs2"));
        assert!(m(".../*cinematic/...", "/x/my_cinematic/y/z.cs2"));
        assert!(!m(".../*cinematic/...", "/x/my_cinematic_z.cs2"));
        assert!(m(".../*_prop*...", "/a_prop.cs2"));
        assert!(m("..._gateway*", "/fort/stone_gateway.cs2"));
        assert!(!m("*.cs2", "sub/a.cs2"));
        assert!(m("a*b*c", "axxbybc"));
        assert!(!m("a*b*c", "axxbyb"));
        assert!(m("", ""));
        assert!(m("...x/*a*/c", "/x/ba/x/aab/c"));
        // Many wildcards on a long name don't take for ever.
        assert!(!m(&("*a".repeat(30) + "b"), &"a".repeat(2000)));
        assert!(!m(&("...a".repeat(30) + "b"), &"a".repeat(2000)));
    }

    #[test]
    fn rules_cascade_from_the_root_down() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("raw_data");
        let deep = raw.join("Man").join("Helmets").join("tex");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(dir.path().join("rules.bob"), "[Texture]\r\nOutside = true\r\n").unwrap();
        std::fs::write(
            raw.join("rules.bob"),
            "[Texture]\r\n\t<Files> = ..._diffuse.*, ..._ao.*\r\n\tCompressionFormat = dxt1\r\n\tNeedGammaCorrection = true\r\n",
        )
        .unwrap();
        std::fs::write(raw.join("Man").join("rules.bob"), "[+Texture]\nTargetPath = VariantMeshes\\_VariantModels\\\n").unwrap();
        std::fs::write(
            raw.join("Man/Helmets/rules.bob"),
            "[+Texture]\nMaxSize = 512\n[+Texture]\n<Files> = ...*specular*...\nMaxSize = 256\n",
        )
        .unwrap();

        let file = deep.join("a_diffuse.tga");
        let v = Rules::covering(&file).section("texture").unwrap();
        assert_eq!((v.get("CompressionFormat"), v.get("MaxSize"), v.get("Outside")), (Some("dxt1"), Some("512"), None));
        assert!(v.on("NeedGammaCorrection"));
        assert_eq!(v.target(&file).as_deref(), Some("variantmeshes/_variantmodels/helmets/tex"));

        std::fs::write(deep.join("rules.bob"), "[+Texture]\nTargetPath = RigidModels\\prop\\_\n").unwrap();
        assert_eq!(
            Rules::covering(&deep.join("sub/a.tga")).section("Texture").unwrap().target(&deep.join("sub/a.tga")).unwrap(),
            "rigidmodels/prop"
        );

        let v = Rules::covering(&deep.join("a_specular.tga")).section("Texture").unwrap();
        assert_eq!((v.get("CompressionFormat"), v.get("MaxSize")), (None, Some("256")));
        assert!(Rules::covering(&file).section("Building").is_none());
    }
}
