//! A campaign map's forests: its tree list (`campaign_maps/<map>/display/trees/trees.campaign_tree_list`, version 3), read losslessly and
//! edited by the tree (docs/re/terry.md, "Forests").
//!
//! The trees are filed by model and shared (`Arc`), so that a copy of a forest before an edit costs only the models it changes. A tree keeps
//! its place in its model's list for as long as the map is open ([`TreeId`]): a deleted one stays there as `gone`, and is only left out of
//! the file.

use std::sync::Arc;

/// The list's version, the only one known.
const VERSION: u32 = 3;

/// A tree's bytes in the file.
const RECORD: usize = 15;

/// Every season (spring 1, summer 2, autumn 4, winter 8).
pub const EVERY_SEASON: u8 = 15;

/// How many ways a tree can be turned: by sixths, as the map's hexagons.
pub const TURNS: u8 = 6;

/// A tree's model in the forest's list, and its place among that model's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TreeId {
    pub kind: u32,
    pub tree: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tree {
    /// East, up, north, in the campaign world's units.
    pub at: [f32; 3],

    /// Not 0: farmland clears it (`m_can_be_removed`).
    pub removable: u8,

    /// Sixths of a turn.
    pub turn: u8,

    /// The seasons it stands in, a bit each.
    pub seasons: u8,

    /// Deleted since the file was read.
    pub gone: bool,
}

/// The trees of one model.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeKind {
    /// The model's path as the file writes it.
    path: Arc<[u8]>,
    pub trees: Arc<Vec<Tree>>,
}

impl TreeKind {
    /// The model's path as the game's files are looked for: lower case, `/`.
    pub fn model(&self) -> String {
        model_key(&String::from_utf8_lossy(&self.path))
    }

    pub fn standing(&self) -> usize {
        self.trees.iter().filter(|t| !t.gone).count()
    }
}

pub fn model_key(path: &str) -> String {
    path.to_lowercase().replace('\\', "/")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Forest {
    /// West, south, east and north of the campaign's world.
    pub bounds: [f32; 4],
    pub kinds: Vec<TreeKind>,
}

impl Forest {
    /// # Errors
    ///
    /// Not a tree list of the version known, or one cut short or with bytes after its end.
    pub fn parse(b: &[u8]) -> Result<Self, String> {
        let short = || "the tree list ends too soon".to_owned();
        let take = |at: &mut usize, n: usize| {
            let s = b.get(*at..*at + n);
            *at += n;
            s.ok_or_else(short)
        };
        let u32_of = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        let f32_of = |s: &[u8]| f32::from_bits(u32_of(s));
        let mut at = 0;
        let version = u32_of(take(&mut at, 4)?);
        if version != VERSION {
            return Err(format!("a tree list of version {version}: only {VERSION} is known"));
        }
        let s = take(&mut at, 16)?;
        let bounds: [f32; 4] = std::array::from_fn(|i| f32_of(&s[i * 4..]));
        if bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
            return Err(format!("a tree list of a world of no size: {bounds:?}"));
        }
        let mut kinds = vec![];
        for _ in 0..u32_of(take(&mut at, 4)?) {
            let n = take(&mut at, 2)?;
            let n = usize::from(u16::from_le_bytes([n[0], n[1]]));
            let path = Arc::from(take(&mut at, n)?);
            let count = u32_of(take(&mut at, 4)?) as usize;
            let records = take(&mut at, count.checked_mul(RECORD).ok_or_else(short)?)?;
            let trees = records
                .as_chunks::<RECORD>()
                .0
                .iter()
                .map(|r| Tree {
                    at: std::array::from_fn(|i| f32_of(&r[i * 4..])),
                    removable: r[12],
                    turn: r[13],
                    seasons: r[14],
                    gone: false,
                })
                .collect();
            kinds.push(TreeKind { path, trees: Arc::new(trees) });
        }
        if at != b.len() {
            return Err(format!("{} bytes after the tree list's end", b.len() - at));
        }
        Ok(Self { bounds, kinds })
    }

    /// The file, each tree raised by `lift` (its place across and down the map, 0 .. 1). A model none of whose trees stands any more is
    /// left out.
    pub fn write(&self, lift: impl Fn(f64, f64) -> f32) -> Vec<u8> {
        let kinds: Vec<&TreeKind> = self.kinds.iter().filter(|k| k.trees.is_empty() || k.standing() > 0).collect();
        let mut out = VERSION.to_le_bytes().to_vec();
        out.extend(self.bounds.iter().flat_map(|v| v.to_le_bytes()));
        out.extend((kinds.len() as u32).to_le_bytes());
        for k in kinds {
            out.extend((k.path.len() as u16).to_le_bytes());
            out.extend(&*k.path);
            out.extend((k.standing() as u32).to_le_bytes());
            for t in k.trees.iter().filter(|t| !t.gone) {
                let (u, v) = self.across_down(t.at);
                let d = lift(u, v);
                // Nothing added to a tree that stays: not even the sign of a zero changes.
                let y = if d == 0.0 { t.at[1] } else { t.at[1] + d };
                for x in [t.at[0], y, t.at[2]] {
                    out.extend(x.to_le_bytes());
                }
                out.extend([t.removable, t.turn, t.seasons]);
            }
        }
        out
    }

    /// A place of the world as the map's image has it: across and down, 0 .. 1.
    pub fn across_down(&self, at: [f32; 3]) -> (f64, f64) {
        let [x0, z0, x1, z1] = self.bounds.map(f64::from);
        ((f64::from(at[0]) - x0) / (x1 - x0), 1.0 - (f64::from(at[2]) - z0) / (z1 - z0))
    }

    pub fn inside(&self, x: f32, z: f32) -> bool {
        let [x0, z0, x1, z1] = self.bounds;
        (x0..=x1).contains(&x) && (z0..=z1).contains(&z)
    }

    /// A tree that stands.
    pub fn tree(&self, id: TreeId) -> Option<&Tree> {
        self.kinds.get(id.kind as usize)?.trees.get(id.tree as usize).filter(|t| !t.gone)
    }

    pub fn standing(&self) -> usize {
        self.kinds.iter().map(TreeKind::standing).sum()
    }

    /// Changes a tree that stands. Whether there is one.
    pub fn edit(&mut self, id: TreeId, f: impl FnOnce(&mut Tree)) -> bool {
        if self.tree(id).is_none() {
            return false;
        }
        f(&mut Arc::make_mut(&mut self.kinds[id.kind as usize].trees)[id.tree as usize]);
        true
    }

    pub fn delete(&mut self, id: TreeId) -> bool {
        self.edit(id, |t| t.gone = true)
    }

    /// One more tree of a model, which joins the list when it is not in it.
    ///
    /// # Errors
    ///
    /// A path too long for the file.
    pub fn add(&mut self, model: &str, tree: Tree) -> Result<TreeId, String> {
        let kind = self.kind_of(model)?;
        let trees = Arc::make_mut(&mut self.kinds[kind].trees);
        trees.push(tree);
        Ok(TreeId { kind: kind as u32, tree: trees.len() as u32 - 1 })
    }

    fn kind_of(&mut self, model: &str) -> Result<usize, String> {
        let key = model_key(model);
        if let Some(k) = self.kinds.iter().position(|k| k.model() == key) {
            return Ok(k);
        }
        if model.is_empty() || model.len() > usize::from(u16::MAX) {
            return Err(format!("no tree can have the model {model:?}"));
        }
        self.kinds.push(TreeKind { path: Arc::from(model.as_bytes()), trees: Arc::default() });
        Ok(self.kinds.len() - 1)
    }

    /// Gives a tree another model: the tree it now is.
    ///
    /// # Errors
    ///
    /// No such tree, or a model no tree can have.
    pub fn set_model(&mut self, id: TreeId, model: &str) -> Result<TreeId, String> {
        let tree = *self.tree(id).ok_or("no such tree")?;
        if self.kinds[id.kind as usize].model() == model_key(model) {
            return Ok(id);
        }
        let new = self.add(model, tree)?;
        self.delete(id);
        Ok(new)
    }
}

#[cfg(test)]
#[path = "forest_test.rs"]
mod tests;
