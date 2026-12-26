//! Height patches (docs/plans/tile_generator.md, P1; `wce_tile::height_patch`): each `WceHeightPatch` owns a height layer of the tile,
//! made from its outline and settings. They are derived data, as the prefabs' ground (`prefab_ground.rs`): a patch moving, its points or
//! settings changing (a value being dragged in the Inspector too), it going (deleted, undone) makes them again, so undo needs nothing of
//! their own. What a layer was made from is in its owner (`height_patch#<id>#<signature>`), so opening a tile does not make them again.
//!
//! They go under the user's layers with the tile generator's (`terrain_layers::UNDER_OWNERS`): hand paint, roads and rivers go over them.
//! A patch adds to the ground under it, so its layer does not depend on that ground.

use std::collections::BTreeMap;

use wce_tile::height_patch::{HeightPatch, OWNER, Settings};
use wce_tile::new_instances::{HEIGHT_PATCH, HEIGHT_PATCH_ID};
use wce_tile::terrain_layers::{Stack, TerrainLayers};
use wce_tile::tile_gen::Grid;

use super::Tile;

/// Changes when the way a patch is made does (its layers are made again on opening).
const MAKING: u64 = 1;

/// A patch on the tile.
pub(crate) struct Patch {
    id: u32,
    patch: HeightPatch,

    /// A combined project's variations it belongs to (empty: all): its layer's.
    variations: Vec<String>,
}

fn fnv(h: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;

fn owner_of(id: u32, signature: u64) -> String {
    format!("{OWNER}{id}#{signature:x}")
}

/// Whether a layer is a height patch's.
#[must_use]
pub fn is_patch_owner(owner: &str) -> bool {
    owner.starts_with(OWNER)
}

/// What a patch's layer is made from.
fn signature(p: &Patch) -> u64 {
    let mut h = fnv(FNV_START, MAKING.to_le_bytes());
    for q in &p.patch.outline {
        h = fnv(h, q[0].to_bits().to_le_bytes().into_iter().chain(q[1].to_bits().to_le_bytes()));
    }

    for (a, v) in p.patch.settings.attributes() {
        h = fnv(h, a.bytes().chain(v.bytes()).chain([0]));
    }

    fnv(h, p.variations.join(",").bytes())
}

/// The tile's grid for the generators.
pub(crate) fn grid_of(p: &wce_tile::tile_project::TileProject) -> Option<Grid> {
    let f = p.height.as_ref()?;
    Some(Grid {
        w: f.width(),
        h: f.height(),
        mpp: (p.mpp_x(), p.mpp_z()),
        border: p.border_m(),
        extent: (p.extent_x(), p.extent_z()),
        unit_scale: p.unit_scale,
    })
}

impl Tile {
    /// Whether an element is a height patch.
    #[must_use]
    pub fn is_height_patch(&self, e: usize) -> bool {
        self.tscene().type_of(e) == HEIGHT_PATCH
    }

    /// A new patch's id: one past the highest.
    pub(super) fn next_patch_id(&self) -> u32 {
        let doc = self.tscene().doc();
        (0..doc.elements().len())
            .filter(|&e| self.is_height_patch(e))
            .filter_map(|e| doc.get(e, HEIGHT_PATCH_ID)?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The patches, in the scene's order, each with its outline in the tile's metres (a value being dragged counts already).
    pub(crate) fn height_patches(&self) -> Vec<Patch> {
        let sc = self.tscene();
        let doc = sc.doc();
        let els = doc.elements();
        let all = &self.project.variations;
        let mut out = vec![];
        for e in (0..els.len()).filter(|&e| els[e].name == HEIGHT_PATCH) {
            let variations = if all.is_empty() { vec![] } else { wce_tile::variations::effective(doc, e, all) };
            if !all.is_empty() && variations.is_empty() {
                continue;
            }

            if !self.shown(e) {
                continue;
            }

            let get = |a: &str| self.drafts.get(&(e, a.to_owned())).cloned().or_else(|| doc.get(e, a));
            let settings = Settings::from_attributes(get);
            let outline = self.polygon_world_points(e).iter().map(|q| [f64::from(q.x), f64::from(q.z)]).collect::<Vec<_>>();
            if outline.len() < 3 {
                continue;
            }

            let id = doc.get(e, HEIGHT_PATCH_ID).and_then(|v| v.parse().ok()).unwrap_or(0);
            let variations = if variations.len() == all.len() { vec![] } else { variations };
            out.push(Patch { id, patch: HeightPatch { outline, settings }, variations });
        }

        out
    }

    /// A hash of the patch settings being dragged.
    fn patch_drafts(&self) -> u64 {
        let mut all =
            self.drafts.iter().filter(|((_, a), _)| a.starts_with("patch_")).map(|((e, a), v)| format!("{e} {a} {v}")).collect::<Vec<_>>();
        all.sort();
        fnv(FNV_START, all.join("|").bytes())
    }

    /// Makes again the layers of the patches that changed, and takes out those of patches that went. Waits for an open stroke.
    /// `sync_terrain_layers` has run; the roads come after.
    pub(super) fn refresh_height_patches(&mut self) {
        if self.stroke_open {
            return;
        }

        let drafts = self.patch_drafts();
        let seen = fnv(
            FNV_START,
            [self.history_version, self.structure_version, self.edits_seen, u64::from(self.patches_stale), drafts]
                .iter()
                .flat_map(|w| w.to_le_bytes()),
        );
        if seen == self.patches_seen {
            return;
        }

        self.patches_seen = seen;
        self.patches_stale = false;
        let made = self
            .project
            .layers
            .as_ref()
            .and_then(|l| l.height.as_ref())
            .map(|s| s.layers.iter().filter(|l| is_patch_owner(&l.owner)).map(|l| l.owner.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        let patches = self.height_patches();
        if made.is_empty() && patches.is_empty() {
            return;
        }

        let wanted = patches.iter().map(|p| owner_of(p.id, signature(p))).collect::<Vec<_>>();
        if made == wanted {
            return;
        }

        if let Err(why) = self.make_height_patches(&patches, &wanted) {
            wce_foundation::log::warn(format!("height patches: {why}"));
        }

        self.layers_shown = true;
        self.roads_stale = true;
        self.rivers_stale = true;
    }

    fn make_height_patches(&mut self, patches: &[Patch], owners: &[String]) -> Result<(), String> {
        wce_foundation::wce_prof!("tile.make_height_patches");
        let grid = grid_of(&self.project).ok_or("the tile has no height map")?;
        let p = &mut self.project;
        let hf = p.height.as_mut().ok_or("the tile has no height map")?;
        let layers = p.layers.get_or_insert_with(TerrainLayers::default);
        let ids = patches.iter().map(|_| layers.new_id()).collect::<Vec<_>>();
        layers.dirty = true;
        let height = layers.height.get_or_insert_with(|| Stack::new(hf));
        height.layers.retain(|l| !is_patch_owner(&l.owner));
        for ((patch, &id), owner) in patches.iter().zip(&ids).zip(owners) {
            let name = format!("Height patch {} ({})", patch.id, patch.patch.settings.shape.name());
            let id = height.add(id, &name, owner);
            let mut px = BTreeMap::new();
            for (x, y, v) in patch.patch.raster(&grid) {
                px.insert((x, y), v);
            }

            for ((x, y), v) in px {
                height.put(id, x, y, &[v]);
            }

            if let Some(l) = height.layers.iter_mut().find(|l| l.id == id) {
                l.variations.clone_from(&patch.variations);
            }
        }

        height.apply_all(hf);
        height.remember();
        p.height_dirty = true;
        Ok(())
    }
}
