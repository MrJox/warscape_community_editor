//! The game's campaign tree models. Woods of them are painted on the Trees layer (`cell_paint`), and are the document's forest
//! (`wce_terrain_editor::forest`); one placed from the Create panel is a prop of the `.terry`, as CA placed some on `main_attila_map`.

use std::collections::BTreeSet;

use wce_editor::editor::Editor;
use wce_scene::render_scene::DocumentId;
use wce_terrain::forest::{Forest, TreeId, model_key};

/// Where the game keeps the models of its campaign trees, as its tree lists write it.
pub const VEGETATION: &str = "RigidModels/campaign/vegetation/";

/// Numbers by chance: the same ones each time the editor is started.
pub struct Chance(u64);

impl Default for Chance {
    fn default() -> Self {
        Self(0x9e37_79b9_7f4a_7c15)
    }
}

impl Chance {
    /// 0 .. 1, without 1 (splitmix64).
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ z >> 31) >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Default)]
pub struct Trees {
    pub(crate) chance: Chance,

    /// Painted where the ground was not all read yet, in a document: they have the land's height without its tiles'.
    pub(crate) guessed: (DocumentId, Vec<TreeId>),

    /// The game's tree models, by the packs they were listed from.
    game: Option<(u64, Vec<String>)>,
}

/// Whether a prop's model is a tree. The game's shader for them takes a place and a turn: it draws every one at
/// [`TREE_SIZE`](crate::prop_models::TREE_SIZE), upright, whatever its transform says.
pub fn is_tree(model: &str) -> bool {
    model_key(model).starts_with(&VEGETATION.to_lowercase())
}

/// A tree's path as a `.terry` writes it (`model` as the game's files are looked for).
pub fn as_prop(model: &str) -> String {
    model.strip_prefix(&VEGETATION.to_lowercase()).map_or_else(|| model.to_owned(), |rest| format!("{VEGETATION}{rest}"))
}

/// A model's path as a tree list writes it: its folder's own separator last.
fn listed(model: &str) -> String {
    let rest = model.strip_prefix(&VEGETATION.to_lowercase()).unwrap_or(model);
    if rest.len() == model.len() {
        return model.to_owned();
    }
    match rest.rsplit_once('/') {
        Some((folder, name)) => format!("{VEGETATION}{folder}\\{name}"),
        None => format!("{VEGETATION}{rest}"),
    }
}

/// The models directly in a folder, of the ones known (both as the game's files are looked for), as a tree list writes them.
pub fn models_in(known: &[String], folder: &str) -> Vec<String> {
    known.iter().filter(|m| m.rsplit_once('/').is_some_and(|(f, _)| f == folder)).map(|m| listed(m)).collect()
}

impl Trees {
    /// The game's tree models and the forest's own.
    pub fn known_models(&mut self, e: &Editor, forest: &Forest) -> Vec<String> {
        if let Some(files) = e.files()
            && self.game.as_ref().is_none_or(|(id, _)| *id != files.mount_id())
        {
            let list = files.list(&VEGETATION.to_lowercase(), "rigid_model_v2").iter().map(|m| model_key(m)).collect();
            self.game = Some((files.mount_id(), list));
        }
        let mut all: BTreeSet<String> = self.game.iter().flat_map(|(_, l)| l.iter().cloned()).collect();
        all.extend(forest.kinds.iter().map(|k| k.model()));
        all.into_iter().collect()
    }
}
