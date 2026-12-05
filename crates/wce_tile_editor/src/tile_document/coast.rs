//! A tile's sea coast (docs/plans/shore_biomes.md, step 7): on a tile of the sea's sets, a shore biome laid along the coastline (the
//! ground at the sea's level, 0 m: `wce_tile::coast`), as a river's or a lake's shore is (`shores.rs`, one part of the shores' parts). Its
//! setting (`wce_tile::biomes::Coast`: the biome, the amounts, the seed) is kept in the tile's biomes file; one undo entry a change.

use std::any::Any;
use std::sync::Arc;

use wce_tile::biomes::Coast;
use wce_tile::coast::Coastline;

use super::{TERRAIN, Tile, TileDocument};
use wce_editor_core::command::Command;

/// How far apart the heights are sampled to trace the coastline (metres).
const TRACE_STEP_M: f32 = 1.0;

/// How far under the sea's level the ground is the sea's (metres): ground at the level is land. A tile's land edges are at 0 m when its
/// heights come from the game's (BOB's export brings every land edge down to 0 within 2 m of it: docs/re/battle_maps.md), and were
/// traced as coast all along them (user, 2026-12-02); the sea's ground is metres under it (the kit's coast tiles: 0.8 m 5 m out).
/// The kit's cliff coasts (`sea_coast` 4 x 3, 6 x 4), their sea's ground at 0 m, have no coastline so (nothing lies along theirs).
const SEA_MARGIN_M: f32 = 0.05;

impl Tile {
    /// The tile's set, by its location (`terrain\tiles\battle\<set>\<tile>`), lowercase; empty when it has none. Not by its folder:
    /// a project's folder need not hold its set.
    pub(crate) fn tile_set(&self) -> String {
        wce_tile::tile_sets::set_of_location(&self.project.info.location).to_lowercase()
    }

    /// Whether the tile has the sea at 0 m round it ([`Tile::has_sea`]: its *Has sea*, else its tile set; as the minimap, the radar and the
    /// roads): a coast shore is laid on these only.
    #[must_use]
    pub fn is_sea_tile(&self) -> bool {
        self.has_sea()
    }

    /// The tile's coast setting (none: no coast shore).
    #[must_use]
    pub fn coast(&self) -> Option<&Coast> {
        self.project.coast.as_ref()
    }

    /// The coast biome a new coast takes: a landing tile's sandy beach, else a rocky coast (as the kit's tiles of those sets have).
    #[must_use]
    pub fn default_coast_biome(&self) -> &'static str {
        if self.tile_set() == "sea_coast_landing" { wce_tile::shores::SANDY_BEACH } else { wce_tile::shores::ROCKY_COAST }
    }

    /// The coast's shore biome: the tile's copy of its name, else the built-in one, else a rocky coast.
    #[must_use]
    pub fn coast_biome(&self) -> wce_tile::biomes::Biome {
        let name = self.coast().map_or(wce_tile::shores::ROCKY_COAST, |c| c.biome.as_str());
        self.biome_named(name)
            .filter(|b| b.shore)
            .or_else(|| self.biome_named(wce_tile::shores::ROCKY_COAST))
            .unwrap_or_else(|| wce_tile::shores::coast_presets().remove(1))
    }

    /// The coastline of the tile's ground at the sea's level (over the tile, not its border: the coast shore stops at the tile's edge, as
    /// the biome areas do), traced again only when the heights changed. None but on a sea tile with a coast setting, or with no line.
    pub(super) fn coastline(&self) -> Option<Arc<Coastline>> {
        if self.coast().is_none() || !self.is_sea_tile() {
            return None;
        }

        let (ex, ez) = (self.extent_x() as f32, self.extent_z() as f32);
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.project.height.as_ref().map(|hf| hf.version()).hash(&mut h);
            (ex.to_bits(), ez.to_bits()).hash(&mut h);
            h.finish()
        };
        if let Some((k, line)) = self.coastline_cache.borrow().as_ref()
            && *k == key
        {
            return (!line.lines.is_empty()).then(|| line.clone());
        }

        wce_foundation::wce_prof!("tile.coastline");
        // Traced where the ground goes under the margin; its water's height still the sea's (the layers' depths are under it).
        let mut line = Coastline::trace(&|x, z| self.terrain_height(x, z), [0.0, 0.0, ex, ez], TRACE_STEP_M, -SEA_MARGIN_M);
        line.level = 0.0;
        let line = Arc::new(line);
        *self.coastline_cache.borrow_mut() = Some((key, line.clone()));
        (!line.lines.is_empty()).then_some(line)
    }
}

impl Tile {
    /// The coastline's length (metres) as traced; none without a coast.
    #[must_use]
    pub fn coastline_length(&self) -> Option<f32> {
        self.coastline().map(|l| l.length())
    }

    /// The coastline's lines as traced: each one's length (metres), first and last point (a script's look).
    #[must_use]
    pub fn coastline_lines(&self) -> Vec<(f32, [f32; 2], [f32; 2])> {
        self.coastline().map_or_else(Vec::new, |c| {
            c.lines
                .iter()
                .map(|l| {
                    let len = l.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
                    (len, l[0], l[l.len() - 1])
                })
                .collect()
        })
    }

    /// How many things the coast's shore holds now.
    #[must_use]
    pub fn coast_item_count(&self) -> usize {
        self.shore_items().filter(|i| i.area == super::generated::COAST_ELEM).count()
    }
}

impl TileDocument {
    /// Sets the tile's coast (none: no coast shore): one undo entry, none when it is so already.
    pub fn set_coast(&mut self, coast: Option<Coast>) {
        let before = self.tile().project.coast.clone();
        if before == coast {
            return;
        }

        let name = match &coast {
            Some(c) if before.is_some() => format!("Coast {}", c.biome),
            Some(_) => "Coast on".to_owned(),
            None => "Coast off".to_owned(),
        };
        self.end_stroke();
        self.history.push(Box::new(CoastCommand { name, before, after: coast }));
    }
}

/// A change of the tile's coast.
struct CoastCommand {
    name: String,
    before: Option<Coast>,
    after: Option<Coast>,
}

impl Command<Tile> for CoastCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        t.project.coast.clone_from(&self.after);
        t.project.biomes_dirty = true;
    }

    fn revert(&mut self, t: &mut Tile) {
        t.project.coast.clone_from(&self.before);
        t.project.biomes_dirty = true;
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
