//! The tile generator on the open tile (docs/plans/tile_generator.md; `wce_tile::tile_gen`): a profile's stages run over the tile's own
//! heights, each stage's height layer laid as a terrain layer it owns (`tile_gen#<stage>`), over the user's; the record (seed, profile,
//! rerolls) kept with the tile and saved as `tile_gen.wce`. Generating again or rerolling a stage makes every stage's layers again from
//! the record (the stages not rerolled come out the same). One undo entry each.

use std::any::Any;

use wce_editor_core::command::Command;
use wce_editor_core::document::Document;
use wce_tile::terrain_layers::{Stack, TerrainLayers};
use wce_tile::tile_gen::record::Record;
use wce_tile::tile_gen::{self, Grid, OWNER};

use super::layers::LayerType;
use super::{TERRAIN, Tile, TileDocument};

impl TileDocument {
    /// The open tile's generator record, None when it was not generated.
    #[must_use]
    pub fn tile_gen_record(&self) -> Option<&Record> {
        self.project().tile_gen.as_ref()
    }

    /// The tile set the open tile is of: its entry's `tile_set`, else the folder its entry's folders are in (`.../battle/<tile
    /// set>/<size>/<variation>`).
    #[must_use]
    pub fn tile_set_name(&self) -> String {
        let p = self.project();
        match p.entry.as_ref().map(wce_formats::tile_entry::TileEntry::tile_set).filter(|s| !s.is_empty()) {
            Some(set) => set,
            None => p.dir.ancestors().nth(2).and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    /// Generates the open tile by `seed` with a profile (by name; None: the first whose tile sets match the tile's), its rerolls
    /// forgotten. One undo entry; what it made.
    ///
    /// # Errors
    ///
    /// No such profile (or none for the tile set), the tile has no height map, or a stage fails.
    pub fn generate_tile(&mut self, seed: u64, profile: Option<&str>) -> Result<String, String> {
        let profiles = tile_gen::profile::profiles();
        let p = match profile {
            Some(name) => profiles.named(name).ok_or_else(|| format!("no tile generator profile {name}"))?,
            None => {
                let set = self.tile_set_name();
                profiles.for_tile_set(&set).ok_or_else(|| format!("no tile generator profile for the tile set {set}: name one"))?
            }
        };

        self.apply_tile_gen(Record::new(seed, &p.name), "Generate tile")
    }

    /// Rerolls one stage of the open generated tile (a new seed for it), the others' kept. One undo entry; what it made.
    ///
    /// # Errors
    ///
    /// The tile was not generated, its profile has no such stage or is gone, or a stage fails.
    pub fn reroll_tile_stage(&mut self, stage: &str) -> Result<String, String> {
        let mut record = self.tile_gen_record().cloned().ok_or("the tile was not generated")?;
        let profile = tile_gen::profile::profiles().named(&record.profile).ok_or_else(|| format!("no profile {}", record.profile))?;
        if !profile.stages.iter().any(|s| s.id() == stage) {
            let ids = profile.stages.iter().map(|s| s.id()).collect::<Vec<_>>().join(", ");
            return Err(format!("profile {} has no stage {stage} (it has {ids})", record.profile));
        }

        record.reroll(stage);
        self.apply_tile_gen(record, &format!("Reroll {stage}"))
    }

    /// Takes the generator's layers and record off the tile (the tile as it was before it was generated, the user's edits since kept).
    /// One undo entry; false when the tile was not generated.
    pub fn remove_tile_gen(&mut self) -> bool {
        if self.tile_gen_record().is_none() && !self.has_tile_gen_layers() {
            return false;
        }

        self.end_stroke();
        let before = self.history().position();
        self.change_stack("Remove generated tile", LayerType::Height, |p| {
            if let Some(s) = p.layers.as_mut().and_then(|l| l.height.as_mut()) {
                s.layers.retain(|l| !l.owner.starts_with(OWNER));
            }
        });
        self.set_tile_gen_record(None);
        let n = self.history().position() - before;
        if n > 1 {
            self.join_last(n, "Remove generated tile");
        }

        true
    }

    fn has_tile_gen_layers(&self) -> bool {
        self.project().layers.as_ref().and_then(|l| l.height.as_ref()).is_some_and(|s| s.layers.iter().any(|l| l.owner.starts_with(OWNER)))
    }

    fn set_tile_gen_record(&mut self, record: Option<Record>) {
        let before = self.tile_gen_record().cloned();
        if before != record {
            self.history.push(Box::new(TileGenRecordCommand { before, after: record }));
        }
    }

    /// Runs a record's stages over the tile's heights without the generator's layers, and lays their layers in place of those.
    fn apply_tile_gen(&mut self, record: Record, name: &str) -> Result<String, String> {
        let profile = tile_gen::profile::profiles().named(&record.profile).ok_or_else(|| format!("no profile {}", record.profile))?;
        self.end_stroke();
        let t = self.tile_mut();
        t.sync_terrain_layers();
        let p = &mut t.project;
        let (w, h) = p.height.as_ref().map(|f| (f.width(), f.height())).ok_or("the tile has no height map")?;
        let grid = Grid {
            w,
            h,
            mpp: (p.mpp_x(), p.mpp_z()),
            border: p.border_m(),
            extent: (p.extent_x(), p.extent_z()),
            unit_scale: p.unit_scale,
        };

        // The tile's heights as they would be without the generator.
        let base = match p.layers.as_ref().and_then(|l| l.height.as_ref()) {
            Some(s) => s.composite(&|l| !l.owner.starts_with(OWNER)),
            None => {
                let f = p.height.as_ref().expect("checked above");
                (0..h).flat_map(|y| (0..w).map(move |x| f.metres(x, y) as f32)).collect()
            }
        };
        let outputs = tile_gen::run(profile, &grid, &base, &record)?;

        // The height stack first, so that the undo entry's state before has it.
        let layers = p.layers.get_or_insert_with(TerrainLayers::default);
        let f = p.height.as_mut().expect("checked above");
        layers.height.get_or_insert_with(|| Stack::new(f));
        let ids = outputs.iter().map(|_| layers.new_id()).collect::<Vec<_>>();

        let before = self.history().position();
        self.change_stack(name, LayerType::Height, |p| {
            let Some(s) = p.layers.as_mut().and_then(|l| l.height.as_mut()) else { return };
            s.layers.retain(|l| !l.owner.starts_with(OWNER));
            for (o, &id) in outputs.iter().zip(&ids) {
                let Some(samples) = &o.output.height else { continue };
                let id = s.add(id, &format!("Generated {}", o.id), &format!("{OWNER}{}", o.id));
                for y in 0..h {
                    for x in 0..w {
                        let v = samples[(y * w + x) as usize];
                        if v != 0.0 {
                            s.put(id, x, y, &[v]);
                        }
                    }
                }
            }
        });
        self.set_tile_gen_record(Some(record.clone()));
        let n = self.history().position() - before;
        if n > 1 {
            self.join_last(n, name);
        }

        let mut made = vec![format!("profile {}, seed {}", record.profile, record.seed)];
        made.extend(outputs.iter().map(|o| o.output.summary.clone()).filter(|s| !s.is_empty()));
        Ok(made.join("; "))
    }
}

/// A change of the tile's generator record.
struct TileGenRecordCommand {
    before: Option<Record>,
    after: Option<Record>,
}

impl Command<Tile> for TileGenRecordCommand {
    fn name(&self) -> String {
        "Tile generator record".to_owned()
    }

    fn apply(&mut self, t: &mut Tile) {
        t.project.tile_gen.clone_from(&self.after);
        t.project.tile_gen_dirty = true;
    }

    fn revert(&mut self, t: &mut Tile) {
        t.project.tile_gen.clone_from(&self.before);
        t.project.tile_gen_dirty = true;
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
