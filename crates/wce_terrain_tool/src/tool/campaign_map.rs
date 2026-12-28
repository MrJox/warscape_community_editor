//! A campaign map's hexes read for its document, once its start is: its regions and towns can be edited from then on
//! (`crate::campaign_map`).

use wce_terrain_editor::hexes::HexRead;

use super::*;

/// A map's hexes being read.
pub(super) struct HexReading {
    id: DocumentId,
    worker: Worker<Result<HexRead, String>>,
}

impl TerrainTool {
    /// Reads the shown campaign map's hexes once, on a worker, and takes them in.
    pub(super) fn read_hexes(&mut self, e: &mut Editor) {
        if let Some(r) = &self.hex_reading {
            let read = match r.worker.poll() {
                Poll::Running => return,
                Poll::Done(read) => read,
                Poll::Failed => Err("their reading stopped".to_owned()),
            };
            let id = r.id;
            self.hex_reading = None;
            match read {
                Ok(read) => {
                    if let Some(d) = e.docs.find_as_mut::<MapDocument>(id) {
                        d.take_hexes(read);
                    }
                }
                Err(err) => e.status(&format!("Terrain: the map's regions and towns can't be edited: {err}"), true),
            }
            return;
        }

        let Some(d) = e.docs.find_as::<MapDocument>(self.shown).filter(|_| self.hexes_read != self.shown) else { return };
        let (Some(campaign), MapKind::Campaign, true) =
            (d.start_tables().map(|t| t.campaign.clone()), map_kind(&d.name).0, d.model().is_some())
        else {
            return;
        };
        self.hexes_read = self.shown;
        let (full, name, copy) = (d.name.clone(), map_kind(&d.name).1.to_owned(), d.restored_from.clone());
        let Ok(i) = self.inputs(e, &full) else { return };
        let worker = Worker::spawn("campaign hexes", move || {
            let started = std::time::Instant::now();
            let source = CampaignSource::open(i.files.clone().ok_or("no game files")?, i.game, i.install.clone())?;
            let read = HexRead::new(&source, &name, &campaign, &i.start.projects, copy.as_deref());
            log::info(format!("terrain: the hexes of {name} read ({:.1} s)", started.elapsed().as_secs_f64()));
            read
        });
        self.hex_reading = Some(HexReading { id: self.shown, worker });
    }

    /// What the right-click menu asked for.
    pub(super) fn settlement_asked(
        &mut self,
        e: &mut Editor,
        asked: crate::armies::Asked,
        places: &wce_terrain_io::attila::places::Places,
    ) -> Result<String, String> {
        use crate::armies::Asked;
        match asked {
            Asked::New(at) => {
                let shown = self.armies.shown(e, self.shown).ok_or("the campaign's start is not read")?;
                let wanted = self.settlements.making.wanted.clone();
                let said = self.settlements.create(e, self.shown, &shown, places, &wanted, at)?;
                self.settlements.making.wanted.name.clear();
                self.armies.selected = None;
                e.pending_focus = Some("Inspector".to_owned());
                Ok(said)
            }
            Asked::Delete(region) => {
                let heir = self.settlements.heir(e, self.shown, &region).ok_or("the map's regions are still being read")?;
                self.settlements.delete(e, self.shown, places, &region, &heir)
            }
        }
    }

    /// A part of a region's town dragged to a hex with the gizmo, and let go (scripts).
    pub(super) fn drag_town(
        &mut self,
        e: &mut Editor,
        region: &str,
        part: wce_terrain_io::attila::map_source::edits::Part,
        to: crate::armies::Cell,
    ) -> Result<String, String> {
        use wce_editor::tool::Tool;
        let parts = crate::settlements::Settlements::parts_on_map(e, self.shown, region);
        self.settlements.towns.clicked = parts.iter().find(|p| p.0 == part).map(|p| p.1);
        (self.settlements.selected, self.armies.selected) = (Some(region.to_owned()), None);
        self.set_page(Page::Campaign);
        self.follow_page(e);
        let (places, frame) = self.figures.places().zip(self.view.frame()).ok_or("the map is not read")?;
        let view = &self.view;
        self.settlements.towns.follow(e, self.shown, Some(region), Some(&places), Some(&frame), &|x, z| view.ground_at(x, z));
        let mut at = self.tool_gizmo(e, true).ok_or("no gizmo at it")?;
        let (x, z) = crate::armies::frame_point(&frame, places.grid().world, places.grid().centre(to));
        (at.m[0][3], at.m[2][3]) = (x as f32, z as f32);
        self.tool_gizmo_moved(e, &at);
        self.gizmo_let_go(e).ok_or("nothing was dragged")?
    }

    /// Waits until the shown map's hexes are read (scripts).
    pub(super) fn settle_hexes(&mut self, e: &mut Editor, max: std::time::Duration) -> Result<(), String> {
        let t0 = std::time::Instant::now();
        loop {
            self.read_hexes(e);
            if e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| d.hexes().is_some()) {
                return Ok(());
            }
            if self.hex_reading.is_none() || t0.elapsed() > max {
                return Err("the map's hexes are not read".to_owned());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
