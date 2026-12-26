//! The textures an imported model needs and nothing has: a CS2 names each by its path on the artist's machine, and one that is there can
//! be imported along.

use std::path::{Path, PathBuf};

use wce_formats::texture_convert::{TextureName, TextureRole};

use crate::look::{Batch, Choices, look};
use crate::names;
use crate::problem::Problem;
use crate::settings::{Project, loose_path};

/// A texture of the game and the files the CS2 says it is made of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    /// Its path in the game.
    pub game: String,

    /// What the shader uses it as, for a file whose name doesn't say.
    pub role: Option<TextureRole>,

    /// Paths on the artist's machine, the first the one that names it.
    pub paths: Vec<String>,
}

/// A texture that can be imported: its files are on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub game: String,
    pub role: Option<TextureRole>,
    pub files: Vec<PathBuf>,
}

impl Stored {
    fn stem(&self) -> &str {
        names::split(self.game.rsplit('/').next().unwrap_or_default()).0
    }

    /// The files to import for it.
    ///
    /// # Errors
    ///
    /// Why there are none, to go behind the first one's path; empty: it isn't there.
    fn files(&self) -> Result<Wanted, &'static str> {
        let first = self.paths.first().ok_or("")?;
        let file = local(first)?;
        let ending = names::split(first).1;
        let named = |path: &Path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            TextureName::of(&names::game_name(names::split(&name).0))
        };
        let own = named(&file);
        match ending.as_str() {
            "dds" if names::game_name(names::split(file_name(first)).0) == self.stem() => {
                return Ok(Wanted { game: self.game.clone(), role: None, files: vec![file] });
            }

            "tga" if own.output == self.stem() => {}
            "tga" | "dds" => {
                return Err("its name is not one the game's texture can be made from: end it with _gloss, _level or _mask1 to _mask3");
            }
            _ => return Err("save it as TGA"),
        }

        // The other parts, from the same folder: an asset has one.
        let mut files = vec![file];
        for path in self.paths[1..].iter().filter_map(|p| local(p).ok()) {
            if path.parent() == files[0].parent() && named(&path).output == own.output && !files.contains(&path) {
                files.push(path);
            }
        }

        Ok(Wanted { game: self.game.clone(), role: self.role.filter(|_| own.role == TextureRole::Plain), files })
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// The file at a path a CS2 has. The file may be a stranger's, so nothing is asked of another computer: opening such a path signs in there.
fn local(path: &str) -> Result<PathBuf, &'static str> {
    if path.starts_with(['/', '\\']) && path[1..].starts_with(['/', '\\']) {
        return Err("on another computer: import it by hand");
    }

    let file = PathBuf::from(path);
    if file.is_absolute() && file.is_file() { Ok(file) } else { Err("") }
}

/// What becomes of a model's textures.
#[derive(Debug, Default)]
pub struct Found {
    /// Neither the project nor the game has them; they can be imported.
    pub wanted: Vec<Wanted>,

    /// The game has a texture of that name and uses it, though the file named is here.
    pub theirs: Vec<Wanted>,
    pub problem: Option<Problem>,
}

/// Looks for a model's textures. `loose`: if the project has a file; `packs`: if the game or a mod has.
pub fn find(stored: &[Stored], loose: &dyn Fn(&str) -> bool, packs: &dyn Fn(&str) -> bool) -> Found {
    let mut out = Found::default();
    let mut missing = vec![];
    for s in stored.iter().filter(|s| !loose(&s.game) && !wce_vfs::uses::stand_in(&s.game)) {
        match (s.files(), packs(&s.game)) {
            (Ok(w), false) => out.wanted.push(w),
            (Ok(w), true) => out.theirs.push(w),
            (Err(why), false) => {
                let path = s.paths.first().map_or("", String::as_str);
                missing.push(format!("{} (`{path}`{}{why})", s.stem(), if why.is_empty() { "" } else { ", " }));
            }

            (Err(_), true) => {}
        }
    }

    if !missing.is_empty() {
        out.problem = Some(Problem::warning(format!(
            "neither the project nor the game has these textures, and they are not where the file says: {}",
            missing.join("; ")
        )));
    }

    out
}

/// Looks at textures a model needs, to import them to where it looks for them. Those the project has by now are left out.
pub fn textures(project: &Project, wanted: &[Wanted]) -> Vec<(Choices, Batch)> {
    let mut seen: Vec<&str> = vec![];
    let mut out = vec![];
    for w in wanted {
        if seen.contains(&w.game.as_str()) || loose_path(project, &w.game).is_ok_and(|p| p.is_file()) {
            continue;
        }

        seen.push(&w.game);
        let folder = w.game.rsplit_once('/').map_or("", |g| g.0).to_owned();
        let choices = Choices { target: Some(folder.clone()), role: w.role, ..Choices::default() };
        let mut batch = look(project, &w.files, &choices);
        for a in &mut batch.assets {
            // Imported to another folder before, it would be moved from there.
            if let Some(last) = a.last.as_ref().filter(|l| l.target != folder) {
                a.problems.push(Problem::error(format!("it is imported already, to {}, but the building looks in {folder}", last.target)));
            }
        }

        out.push((choices, batch));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = "rigidmodels/buildings/textures";

    fn stored(game: &str, paths: &[&Path]) -> Stored {
        let paths = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        Stored { game: format!("{FOLDER}/{game}.dds"), role: Some(TextureRole::Colour), paths }
    }

    #[test]
    fn what_nothing_has_is_taken_from_where_the_file_says() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in
            ["a_diffuse.tga", "Plain One.tga", "a_gloss.tga", "a_level.tga", "a_normal.psd", "x_shine.tga", "b_diffuse.dds", "own.tga"]
        {
            std::fs::write(at(name), b"x").unwrap();
        }

        let all = [
            stored("a_diffuse", &[&at("a_diffuse.tga")]),
            stored("plain_one", &[&at("Plain One.tga")]),
            stored("a_gloss_map", &[&at("a_gloss.tga"), &at("a_level.tga"), &at("b_level.tga")]),
            stored("b_diffuse", &[&at("b_diffuse.dds")]),
            stored("a_normal", &[&at("a_normal.psd")]),
            stored("x_gloss_map", &[&at("x_shine.tga")]),
            stored("gone_diffuse", &[&at("gone_diffuse.tga")]),
            stored("far_diffuse", &[Path::new("//somewhere/share/far_diffuse.tga")]),
            stored("near_diffuse", &[Path::new("near_diffuse.tga")]),
            stored("own", &[&at("own.tga")]),
            stored("loose", &[&at("a_diffuse.tga")]),
            stored("packed", &[&at("gone.tga")]),
        ];
        let is = |names: &'static [&'static str]| move |p: &str| names.iter().any(|n| p == format!("{FOLDER}/{n}.dds"));
        let found = find(&all, &is(&["loose"]), &is(&["own", "packed"]));
        let names = |w: &[Wanted]| w.iter().map(|w| w.game[FOLDER.len() + 1..].to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&found.wanted), ["a_diffuse.dds", "plain_one.dds", "a_gloss_map.dds", "b_diffuse.dds"]);
        assert_eq!(names(&found.theirs), ["own.dds"]);
        assert_eq!(found.wanted[2].files, [at("a_gloss.tga"), at("a_level.tga")]);
        assert_eq!(found.wanted.iter().map(|w| w.role).collect::<Vec<_>>(), [None, Some(TextureRole::Colour), None, None]);
        let said = found.problem.unwrap().text;
        for part in [
            "a_normal (",
            "save it as TGA",
            "x_gloss_map (",
            "end it with _gloss",
            "gone_diffuse.tga`)",
            "on another computer",
            "near_diffuse (",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }

        assert!(!said.contains("packed") && !said.contains("loose"), "{said}");
    }
}
