//! What the canvas of `.twui.xml` layouts reads besides the layout, kept until it is out of date: the game's font categories, loc strings and DB,
//! the layouts it uses (templates, embedded ones) and the data its scripts publish.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use wce_formats::xml_doc::XmlDoc;
use wce_foundation::log;
use wce_scene::render_scene::DocumentId;
use wce_ui_model::cco::Val;
use wce_ui_model::lua;
use wce_ui_model::twui_layout::{FontCats, parse_font_categories};
use wce_ui_model::ui_db::UiDb;
use wce_vfs::Vfs;

/// Files with the time each had when it was read (None: it was not there).
type Stamps = HashMap<PathBuf, Option<SystemTime>>;

/// A script (where it is from, its text).
type Script = (String, String);

#[derive(Default)]
pub(crate) struct TwuiFiles {
    /// How often what was read has been forgotten: what was made of it before is out of date.
    generation: u64,
    /// The mount of the game's files (`Files::mount_id`) and the document the rest was read for.
    read_for: (u64, Option<DocumentId>),
    /// The game's font categories (`ui/fontcategories.xml`).
    cats: Option<Rc<FontCats>>,
    /// The files `loc` and `db` were read from ([`text_and_tables`]).
    data_from: Stamps,
    loc: Option<Rc<HashMap<String, String>>>,
    /// The DB the layouts' contexts read (factions, court titles, effects).
    db: Option<Rc<UiDb>>,
    /// Layouts by path (None: not found).
    layouts: RefCell<HashMap<String, Option<Rc<XmlDoc>>>>,
    /// The scripts that publish data: the packs', and those of the open layout's own data folder.
    pack_scripts: Option<Vec<Script>>,
    folder_scripts: Option<Vec<Script>>,
    /// The data published for script ids (None: no script publishes it).
    packs: HashMap<String, Option<Val>>,
    /// The files on disk that `layouts` came from, or would have, and `folder_scripts`.
    on_disk: RefCell<Stamps>,
}

impl TwuiFiles {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Forgets what was read of the open layout's data folder: another one, or its files changed.
    pub(crate) fn forget_folder(&mut self) {
        self.generation += 1;
        self.layouts.get_mut().clear();
        self.on_disk.get_mut().clear();
        self.folder_scripts = None;
        self.packs.clear();
    }

    /// Forgets what was read for another document or other files: the layouts with every document, as the one before may have been a
    /// template, saved since; the rest when the files were mounted again or the project's changed (`mount`, a save too).
    pub(crate) fn forget_stale(&mut self, mount: u64, vfs: Option<&Vfs>, doc: Option<DocumentId>) {
        let now = (mount, doc);
        if now == self.read_for {
            return;
        }

        self.forget_folder();
        if now.0 != self.read_for.0 {
            self.cats = None;
            self.pack_scripts = None;
            let from = vfs.map(text_and_tables).unwrap_or_default();
            if from != self.data_from {
                self.data_from = from;
                self.loc = None;
                self.db = None;
            }
        }

        self.read_for = now;
    }

    /// Forgets the layouts and scripts of folders when one of them changed on disk, or one that was missing appeared.
    pub(crate) fn watch(&mut self) {
        if self.on_disk.get_mut().iter().any(|(path, time)| modified(path) != *time) {
            self.forget_folder();
        }
    }

    pub(crate) fn cats(&mut self, vfs: Option<&Vfs>) -> Rc<FontCats> {
        self.cats
            .get_or_insert_with(|| {
                let text = vfs.and_then(|v| v.read("ui/fontcategories.xml").ok());
                Rc::new(text.map(|b| parse_font_categories(&b)).unwrap_or_default())
            })
            .clone()
    }

    pub(crate) fn loc(&mut self, vfs: Option<&Vfs>) -> Rc<HashMap<String, String>> {
        self.loc
            .get_or_insert_with(|| {
                let loc = vfs.map(wce_ui_model::loc::load_loc).unwrap_or_default();
                log::info(format!("UI: {} loc strings", loc.len()));
                Rc::new(loc)
            })
            .clone()
    }

    /// The DB, and whether it was read just now.
    pub(crate) fn db(&mut self, vfs: Option<&Vfs>, schema: Option<&Path>) -> (Rc<UiDb>, bool) {
        if let Some(db) = &self.db {
            return (db.clone(), false);
        }

        let loc = self.loc(vfs);
        let db = Rc::new(match (vfs, schema) {
            (Some(v), Some(schema)) => UiDb::load(v, schema, &loc),
            _ => UiDb::default(),
        });
        log::info(format!("UI: {} factions, {} campaigns, {} court titles", db.factions.len(), db.campaigns.len(), db.posts.len()));
        self.db = Some(db.clone());
        (db, true)
    }

    /// A layout another one uses, by its path: from `roots` (the open layout's data folder, the project's), then from the packs.
    pub(crate) fn layout(&self, path: &str, roots: &[PathBuf], vfs: Option<&Vfs>) -> Option<Rc<XmlDoc>> {
        if let Some(known) = self.layouts.borrow().get(path) {
            return known.clone();
        }

        let loose = roots.iter().map(|r| r.join(path)).find_map(|file| {
            self.on_disk.borrow_mut().insert(file.clone(), modified(&file));
            std::fs::read(file).ok()
        });
        let bytes = loose.or_else(|| vfs.and_then(|v| v.read(&path.to_lowercase()).ok()));
        let layout = bytes.and_then(|b| XmlDoc::parse(b).ok()).map(Rc::new);
        self.layouts.borrow_mut().insert(path.to_owned(), layout.clone());
        layout
    }

    /// The data the game's scripts publish for the script ids `ids` of a layout; the scripts of its data folder `folder` go first.
    pub(crate) fn published(&mut self, ids: &[String], folder: Option<&Path>, vfs: Option<&Vfs>) -> HashMap<String, Val> {
        let new: Vec<&String> = ids.iter().filter(|id| !self.packs.contains_key(*id)).collect();
        if !new.is_empty() {
            let on_disk = self.on_disk.get_mut();
            let of_folder = self.folder_scripts.get_or_insert_with(|| {
                let mut files = vec![];
                if let Some(folder) = folder {
                    lua_files(&folder.join("script"), &mut files);
                }

                files.sort();
                let scripts = publishing(files.iter().map(|f| (f.display().to_string(), std::fs::read(f).ok())));
                on_disk.extend(scripts.iter().map(|(from, _)| (PathBuf::from(from), modified(Path::new(from)))));
                scripts
            });
            let of_packs = self.pack_scripts.get_or_insert_with(|| {
                vfs.map(|v| publishing(v.list("script/", ".lua").into_iter().map(|p| (p.to_owned(), v.read(p).ok())))).unwrap_or_default()
            });
            for id in new {
                let found = find_data(id, of_folder.iter().chain(of_packs.iter()));
                match &found {
                    Some((_, from)) => log::info(format!("UI: data of '{id}' from {from}")),
                    None => log::info(format!("UI: no script publishes '{id}'")),
                }

                self.packs.insert(id.clone(), found.map(|(data, _)| data));
            }
        }

        ids.iter().filter_map(|id| Some((id.clone(), self.packs.get(id)?.clone()?))).collect()
    }
}

/// The scripts that publish data at all, with their texts: a few of the hundreds the game has.
fn publishing(scripts: impl Iterator<Item = (String, Option<Vec<u8>>)>) -> Vec<Script> {
    scripts
        .filter_map(|(from, bytes)| {
            let bytes = bytes?;
            let text = String::from_utf8_lossy(&bytes);
            text.contains(lua::PUBLISH).then(|| (from, text.into_owned()))
        })
        .collect()
}

/// The first data published for a script id, and by which script. An id written as an expression (`PlayersFaction. ... + "_milestone"`) is in
/// no script.
fn find_data<'a>(id: &str, mut scripts: impl Iterator<Item = &'a Script>) -> Option<(Val, &'a str)> {
    if !id.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return None;
    }

    scripts.find_map(|(from, text)| lua::extract_data_pack(text, id).map(|data| (data, from.as_str())))
}

/// What the loc strings and the DB are read from, with the files' times: the packs, and the loose folders' own of them. A layout saved
/// into the project changes none of it, and reading it all takes most of a second.
fn text_and_tables(vfs: &Vfs) -> Stamps {
    let packs = vfs.packs();
    let loose = ["text/", "db/"].into_iter().flat_map(|dir| vfs.list(dir, "")).filter_map(|path| {
        let folder = packs.get(vfs.owner(path)?).filter(|p| p.loose)?;
        Some(folder.path.join(path))
    });
    let packed = packs.iter().filter(|p| !p.loose).map(|p| p.path.clone());
    packed.chain(loose).map(|p| (p.clone(), modified(&p))).collect()
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The `.lua` files under a folder, recursively.
fn lua_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            lua_files(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lua")) {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_script_that_publishes_an_id() {
        let script = |name: &str, text: &[u8]| (name.to_owned(), Some(text.to_vec()));
        let scripts = publishing(
            [
                script("none.lua", b"data_pack = { n = 0 }"),
                script("missing.lua", b"effect.set_context_value( \"other\", computed )"),
                // Not UTF-8: a comment in another encoding.
                script("mod.lua", b"-- \xe9\nlocal data_pack = { n = 1 }\neffect.set_context_value( \"panel\", data_pack )"),
                script("later.lua", b"local t = { n = 2 }\neffect.set_context_value(\"panel\", t)"),
                ("gone.lua".to_owned(), None),
            ]
            .into_iter(),
        );
        assert_eq!(scripts.len(), 3);
        let (data, from) = find_data("panel", scripts.iter()).unwrap();
        assert_eq!((data.get("n"), from), (Some(&Val::Num(1.0)), "mod.lua"));
        assert!(find_data("other", scripts.iter()).is_none());
        assert!(find_data("PlayersFaction.Key + &quot;_turn&quot;", scripts.iter()).is_none());
    }
}
