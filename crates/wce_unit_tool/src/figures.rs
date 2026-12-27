//! The Units panel's pictures, put together on a thread: a unit as it stands in the game, with its mount, in its own colours; a definition
//! on the unit that wears it (the game's default when none does), or a ship. None of it depends on what is open or previewed, so a picture
//! once made stays right until a file it shows changes. The thumbnail renderer then draws them ([`super::thumbs`]).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use wce_formats::variant_mesh::VariantMeshFile;
use wce_foundation::math::{Float3, Float4x4, scaling};
use wce_render::skinned_geometry::PartGeometry;
use wce_render::unit_animation::{UnitInstance, UnitModel};
use wce_render::unit_assembly::{assemble, assemble_ship};
use wce_render::unit_catalog::UnitCatalog;
use wce_scene::render_scene::{Payload, SkinnedPart};
use wce_vfs::Vfs;

use super::ship;
use crate::document::stage_sea;
use crate::library::Wearer;

/// How many are put together ahead of the renderer: few, so that what has come into view is made before what went out of it.
const AHEAD: usize = 3;

/// The sea around a ship reaches this many times its length.
const SEA_REACH: f32 = 6.0;

/// What to put together.
#[derive(Clone, Debug)]
pub(super) enum Figure {
    Unit {
        unit: String,
        faction: String,
    },

    /// `alone`: no unit wears it, it stands on its own skeleton.
    Definition {
        path: String,
        on: Wearer,
        alone: bool,
    },

    Ship {
        path: String,
    },
}

/// The parts of a picture and what they span.
pub(super) type Shown = (Vec<(Float4x4, Payload)>, Option<(Float3, Float3)>);

struct Work {
    ask: Sender<(String, Figure)>,
    made: Receiver<(String, Shown)>,
}

#[derive(Default)]
pub(super) struct Figures {
    work: Option<Work>,
    asked: Vec<String>,
}

impl Figures {
    pub(super) fn has_room(&self) -> bool {
        self.asked.len() < AHEAD
    }

    pub(super) fn asked(&self, id: &str) -> bool {
        self.asked.iter().any(|a| a == id)
    }

    pub(super) fn busy(&self) -> bool {
        !self.asked.is_empty()
    }

    pub(super) fn ask(&mut self, vfs: &Arc<Vfs>, catalog: &Arc<UnitCatalog>, game_units: f32, id: &str, figure: Figure) {
        let work = self.work.get_or_insert_with(|| {
            let (ask, asked) = channel::<(String, Figure)>();
            let (tx, made) = channel();
            let mut maker = Maker { vfs: vfs.clone(), catalog: catalog.clone(), units: game_units.max(1e-3), geometry: HashMap::new() };
            std::thread::spawn(move || {
                for (id, figure) in asked {
                    if tx.send((id, maker.make(&figure))).is_err() {
                        break;
                    }
                }
            });
            Work { ask, made }
        });
        if work.ask.send((id.to_owned(), figure)).is_ok() {
            self.asked.push(id.to_owned());
        }
    }

    /// The next one put together.
    pub(super) fn made(&mut self) -> Option<(String, Shown)> {
        match self.work.as_ref()?.made.try_recv() {
            Ok(made) => {
                self.asked.retain(|a| *a != made.0);
                Some(made)
            }

            // The thread ended (a file it could not take): a new one for the next that is asked for, without the one it ended on.
            Err(TryRecvError::Disconnected) => {
                self.work = None;
                let id = (!self.asked.is_empty()).then(|| self.asked.remove(0))?;
                self.asked.clear();
                Some((id, (vec![], None)))
            }

            Err(TryRecvError::Empty) => None,
        }
    }
}

struct Maker {
    vfs: Arc<Vfs>,
    catalog: Arc<UnitCatalog>,
    units: f32,
    geometry: HashMap<String, Option<Arc<PartGeometry>>>,
}

impl Maker {
    fn make(&mut self, figure: &Figure) -> Shown {
        let vfs = self.vfs.clone();
        let read = |p: &str| vfs.read(p).ok();
        match figure {
            Figure::Unit { unit, faction } => match UnitModel::load(&read, &self.catalog, unit, faction, 1) {
                Ok(model) => self.pose(model.instances(-model.phase, true)),
                Err(_) => (vec![], None),
            },

            Figure::Definition { path, on, alone } => {
                let Some(parts) = assemble(&read, path, 1) else { return (vec![], None) };
                let Ok(mut model) = UnitModel::load(&read, &self.catalog, &on.unit, &on.faction, 1) else { return (vec![], None) };
                if *alone {
                    model.stand_as(&read, &self.catalog, path);
                }

                match &mut model.mount {
                    Some(mount) if on.mount => mount.set_parts(parts),
                    _ => model.man.set_parts(parts),
                }

                // It alone: not the man on the horse, nor what a clip puts in his hands.
                let worn = |i: &UnitInstance| i.mount == on.mount && i.sources.iter().any(Option::is_some);
                self.pose(model.instances(-model.phase, true).into_iter().filter(worn).collect())
            }

            Figure::Ship { path } => {
                let Some(parts) = assemble_ship(&read, path, 1) else { return (vec![], None) };
                let faction = self.catalog.ships.iter().find(|s| path.contains(&s.variant.to_lowercase())).map(|s| s.faction.as_str());
                let colours = faction.and_then(|f| self.catalog.colours.get(f)).copied().unwrap_or([[0.5; 3]; 4]);
                let units = self.units;
                let (mut shown, bounds) =
                    ship::picture(&read, &mut |m| self.geometry_of(m), units, &parts.parts, &ship::at_rest(), colours);

                // Afloat: its origin is its waterline. Not a part of a ship alone, a sail or a shield.
                let tree = read(path).and_then(|b| VariantMeshFile::parse(b).ok());
                if let Some((lo, hi)) = bounds
                    && tree.is_some_and(|t| ship::is_ship(Some(&self.catalog), path, &t))
                {
                    let d = hi - lo;
                    let half = d.x.hypot(d.y).hypot(d.z) * units * SEA_REACH;
                    shown.push((Float4x4::IDENTITY, Payload::Water(stage_sea(units, half))));
                }

                (shown, bounds)
            }
        }
    }

    /// Instances where the preview stands them: on the ground, facing the camera.
    fn pose(&mut self, instances: Vec<UnitInstance>) -> Shown {
        let mut out = vec![];
        let mut span = Span::default();
        for i in instances {
            let world = scaling(i.scale / self.units) * i.local;
            for part in i.instance.parts.iter() {
                span.add(self.geometry_of(&part.model).as_deref(), part, &world, &i.instance.palette, &i.instance.bones);
            }

            out.push((world, Payload::SkinnedInstance(i.instance)));
        }

        let bounds = span.bounds();
        if bounds.is_none() {
            out.clear();
        }

        (out, bounds)
    }

    fn geometry_of(&mut self, model: &str) -> Option<Arc<PartGeometry>> {
        if let Some(g) = self.geometry.get(model) {
            return g.clone();
        }

        // The parts of a few hundred units: started over then.
        if self.geometry.len() > 600 {
            self.geometry.clear();
        }

        let g = self.vfs.read(model).ok().and_then(|b| PartGeometry::decode(&b)).map(Arc::new);
        self.geometry.insert(model.to_owned(), g.clone());
        g
    }
}

/// The box around parts as they are posed.
pub(super) struct Span {
    lo: Float3,
    hi: Float3,
}

impl Default for Span {
    fn default() -> Self {
        Self { lo: Float3::new(f32::MAX, f32::MAX, f32::MAX), hi: Float3::new(f32::MIN, f32::MIN, f32::MIN) }
    }
}

impl Span {
    pub(super) fn add(
        &mut self,
        geometry: Option<&PartGeometry>,
        part: &SkinnedPart,
        world: &Float4x4,
        palette: &[[f32; 12]],
        bones: &[[f32; 12]],
    ) {
        let Some(g) = geometry else { return };
        for p in g.triangles(part, world, palette, bones).into_iter().flatten() {
            self.lo = Float3::new(self.lo.x.min(p.x), self.lo.y.min(p.y), self.lo.z.min(p.z));
            self.hi = Float3::new(self.hi.x.max(p.x), self.hi.y.max(p.y), self.hi.z.max(p.z));
        }
    }

    /// None: nothing was there.
    pub(super) fn bounds(&self) -> Option<(Float3, Float3)> {
        (self.lo.x <= self.hi.x).then_some((self.lo, self.hi))
    }
}
