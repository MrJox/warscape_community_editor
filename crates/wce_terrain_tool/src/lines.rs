//! A campaign map's borders and trade routes in the view (`wce_terrain_io::attila::overlay`, docs/formats/campaign_borders.md), drawn
//! in the overlay pass as the game draws them (`wce_render` `campaign_overlay.rs`): read on a worker for a faction (the borders' colours
//! are the diplomacy's towards it), handed to the scene in the view's frame.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_foundation::log;
use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::{CampaignLines, DocumentId, OverlayCurve, OverlayLine};
use wce_terrain_io::attila::borders::BorderCurve;
use wce_terrain_io::attila::diplomacy::FactionInfo;
use wce_terrain_io::attila::overlay::CampaignOverlay;
use wce_terrain_io::attila::shroud::CampaignShroud;
use wce_terrain_io::attila::start::CampaignSource;

/// The game's constants (RenderDoc, camp_attila and camp_rome2; docs/formats/campaign_borders.md): a border's half width and start /
/// end fade lengths, a trade route's half width (its colour [`RouteClass::rgb`]: Attila's are all the player's own).
const BORDER_HALF_WIDTH: f32 = 0.225;
const BORDER_FADE: f32 = 0.75;
const ROUTE_HALF_WIDTH: f32 = 0.05;

/// What a worker read: the map's factions, the default, the overlay for the faction asked for, and its fog of war at the start when
/// asked (`fog_on`).
type Read = (DocumentId, Result<(Vec<FactionInfo>, Option<String>, CampaignOverlay, Option<CampaignShroud>), String>);

#[derive(Default)]
pub(crate) struct CampaignLinesView {
    /// The document shown and the faction its lines are for.
    pub shown: Option<(DocumentId, String)>,
    pub factions: Vec<FactionInfo>,
    pub faction: Option<String>,

    /// The faction's fog of war at the start, when it is shown (the Terrain panel's switch); none: revealed.
    pub fog: Option<Arc<wce_scene::render_scene::ShroudMap>>,

    /// The fog's read without its texture: what the faction sees ([`CampaignShroud::sees`]: the start's figures it hides).
    pub sight: Option<Arc<CampaignShroud>>,

    /// The Terrain panel's switch: the faction's fog of war at the start (docs/formats/campaign_shroud.md), else revealed (decision 2).
    pub fog_on: bool,
    worker: Option<Worker<Read>>,
    next_id: u64,
}

impl CampaignLinesView {
    /// Reads a campaign map's lines on a worker (`map`: the campaign's folder name) for `faction` (None: the map's default).
    pub fn start(&mut self, e: &Editor, id: DocumentId, map: &str, faction: Option<String>) {
        let Some(files) = e.files() else { return };
        let game = e.game();
        let install = e.settings_ref().game_dir();
        let map = map.to_owned();
        let fog_on = self.fog_on;
        let made = e.docs.find_as::<wce_terrain_editor::MapDocument>(id).and_then(|d| d.start.made.clone());
        let all_routes = e.game().map.campaign_all_trade_routes;
        self.worker = Some(Worker::spawn("campaign lines", move || {
            let r = (|| {
                let source = CampaignSource::open(files, game, install)?.with_start(made);
                let (infos, default) = wce_terrain_io::attila::overlay::factions(&source, &map)?;
                let pick = faction.or_else(|| default.clone());
                let o = wce_terrain_io::attila::overlay::read(&source, &map, pick.as_deref(), all_routes)?;
                let fog = if fog_on {
                    match wce_terrain_io::attila::shroud::read(&source, &map, pick.as_deref()) {
                        Ok(f) => Some(f),
                        Err(err) => {
                            log::warn(format!("terrain: no fog of war: {err}"));
                            None
                        }
                    }
                } else {
                    None
                };
                Ok((infos, default, o, fog))
            })();
            (id, r)
        }));
    }

    /// Takes in what the worker read: the scene's lines for the document shown.
    pub fn poll(&mut self, e: &mut Editor, shown: DocumentId, map: &str) {
        let Some(worker) = &self.worker else { return };
        self.take(e, shown, map, worker.poll());
    }

    /// Waits up to `max` for the worker (scripts: `terrain_settle`), then takes in what it read. False: still reading.
    pub fn wait(&mut self, e: &mut Editor, shown: DocumentId, map: &str, max: std::time::Duration) -> bool {
        let Some(worker) = &self.worker else { return true };
        self.take(e, shown, map, worker.wait_for(max));
        self.worker.is_none()
    }

    fn take(&mut self, e: &mut Editor, shown: DocumentId, map: &str, got: Poll<Read>) {
        match got {
            Poll::Running => {}
            Poll::Done(read) => self.take_read(e, shown, map, read),
            Poll::Failed => {
                self.worker = None;
                log::warn("terrain: no campaign borders: their reading stopped".to_owned());
            }
        }
    }

    fn take_read(&mut self, e: &mut Editor, shown: DocumentId, map: &str, (id, r): Read) {
        self.worker = None;
        if id != shown {
            return;
        }

        match r {
            Ok((infos, _, o, fog)) => {
                log::info(format!(
                    "terrain: the campaign's borders for {}: {} chains, {} trade route segments{}",
                    o.faction,
                    o.borders.len(),
                    o.trade_routes.iter().filter(|s| s.drawn).count(),
                    if o.notes.is_empty() { String::new() } else { format!(" ({})", o.notes.join("; ")) }
                ));
                self.factions = infos;
                self.faction = Some(o.faction.clone());
                self.shown = Some((id, o.faction.clone()));
                self.next_id += 1;
                e.scene.campaign_lines = Some(Arc::new(scene_lines(&o, map, self.next_id)));
                // The fog of war: the game's texture (row 0 south), into the scene's shroud.
                self.sight = None;
                self.fog = fog.map(|f| {
                    log::info(format!(
                        "terrain: the fog of war at the start for {}{}",
                        f.faction,
                        if f.notes.is_empty() { String::new() } else { format!(" ({})", f.notes.join("; ")) }
                    ));
                    // Kept in the read too: the props' trees go by it (`CampaignShroud::explored`).
                    let pixels = f.pixels.clone();
                    let (width, height) = (f.width as u32, f.height as u32);
                    self.sight = Some(Arc::new(f));
                    Arc::new(wce_scene::render_scene::ShroudMap { id: self.next_id, width, height, pixels })
                });
                if let Some(s) = e.scene.campaign_shroud.as_mut() {
                    s.fog.clone_from(&self.fog);
                }
            }

            Err(err) => log::warn(format!("terrain: no campaign borders: {err}")),
        }
    }

    pub fn clear(&mut self, e: &mut Editor) {
        e.scene.campaign_lines = None;
        self.shown = None;
        self.sight = None;
        self.worker = None;
    }
}

/// The overlay in the view's frame: the game's x and z (from the map's west and south edges; the view is the game's hex world, 2 / sqrt
/// 3 longer north to south, as the borders' curves are). The trade routes drawn are the segments the game makes a draw for (flag byte 0
/// is 0, fn 0x10aba960).
fn scene_lines(o: &CampaignOverlay, map: &str, id: u64) -> CampaignLines {
    let curves = |cs: &[BorderCurve]| -> Vec<OverlayCurve> {
        cs.iter().map(|c| OverlayCurve { cp: c.cp, ts: c.ts, uv: [c.uv_offset, c.uv_scale] }).collect()
    };
    let dir = format!("campaign_maps/{map}/display");
    let mut lines: Vec<OverlayLine> = o
        .trade_routes
        .iter()
        .filter(|s| s.drawn)
        .map(|s| OverlayLine {
            texture: format!("{dir}/trade/textures/dotted_line_trade.dds"),
            colour: {
                let [r, g, b] = s.class.rgb();
                [r, g, b, 1.0]
            },
            half_width: ROUTE_HALF_WIDTH,
            length: 0.0,
            fades: [0.0, 0.0],
            curves: curves(&s.curves),
            close_end: true,
            narrows: false,
        })
        .collect();
    lines.extend(o.borders.iter().map(|b| OverlayLine {
        texture: format!("{dir}/borders/textures/{}.dds", if b.internal { "border_internal_diffuse" } else { "border_diffuse" }),
        colour: [b.rgb[0], b.rgb[1], b.rgb[2], 1.0],
        half_width: BORDER_HALF_WIDTH,
        length: b.length,
        fades: [BORDER_FADE, BORDER_FADE],
        curves: curves(&b.curves),
        close_end: true,
        narrows: !b.internal,
    }));
    CampaignLines { id, lines }
}
