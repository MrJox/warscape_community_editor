//! The Export page's Check section: the map's checks (`validate`) on a worker, and their findings, those the Assembly Kit's own copy of a
//! battle map has too in a section of their own.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, styled, theme};
use wce_editor_core::document::Document;
use wce_foundation::log;
use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::DocumentId;
use wce_terrain::MapKind;
use wce_terrain_editor::{MapDocument, MapSource};
use wce_terrain_io::attila::battle_checks::Battles;
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile::battle_map::context::PlacedMap;

use super::open::{OpenInputs, kit_map_dir, map_kind, open_map};
use super::{TerrainTool, kit_roots};
use crate::validate::{Finding, Severity, Sources, Subject, check, mark_own};

/// What was read for a map, kept for the next check: the map's name, the packs and the kits it was read with.
type For = (String, u64, Vec<PathBuf>);

/// What a check of a map takes that its edits don't change.
#[derive(Clone)]
struct Kept {
    of: For,
    battles: Result<Arc<Battles>, String>,

    /// The findings of the Assembly Kit's own copy; none yet, or there is no copy.
    before: Option<Arc<HashSet<String>>>,
}

struct Job {
    of: Moment,
    worker: Worker<(Vec<Finding>, Kept)>,
}

/// A map as it was when it was checked.
struct Moment {
    doc: DocumentId,
    placed: Arc<PlacedMap>,
    revision: u64,
}

impl Moment {
    fn of(doc: DocumentId, d: &MapDocument) -> Self {
        Self { doc, placed: d.placed.clone(), revision: d.terry_revision.now() }
    }

    fn still(&self, d: &MapDocument) -> bool {
        Arc::ptr_eq(&self.placed, &d.placed) && self.revision == d.terry_revision.now()
    }
}

/// The checks of the shown map.
#[derive(Default)]
pub(crate) struct Checks {
    job: Option<Job>,
    kept: Option<Kept>,
    done: Option<Moment>,
    pub(crate) findings: Vec<Finding>,
}

/// The Assembly Kit's own copy of the shown battle map.
enum Before {
    /// The map is that copy, unedited.
    Itself,
    Kit(Box<OpenInputs>),

    /// No kit has it (a mod's map), or it is a campaign map.
    No,
}

/// "2 errors, 1 warnings".
fn counted<'a>(findings: impl Iterator<Item = &'a Finding>) -> String {
    let (mut errors, mut warnings) = (0, 0);
    for f in findings {
        *(if f.severity == Severity::Error { &mut errors } else { &mut warnings }) += 1;
    }

    let of = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    format!("{}, {}", of(errors, "error"), of(warnings, "warning"))
}

impl Checks {
    /// What the last check found, in a line.
    pub(crate) fn said(&self) -> String {
        let own = self.findings.iter().filter(|f| f.own).count();
        let rest = if own > 0 { format!(" ({own} more in the Assembly Kit's own map)") } else { String::new() };
        format!("{}{rest}", counted(self.findings.iter().filter(|f| !f.own)))
    }

    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// The findings of the kit's own copy.
fn findings_before(i: &OpenInputs, of: &Subject, from: &Sources) -> Result<HashSet<String>, String> {
    let l = open_map(i)?;
    let kit = Subject {
        model: l.model,
        placed: l.placed,
        db: l.db,
        fill_messages: l.messages,
        movement: l.movement,
        rules: of.rules.clone(),
        battle: of.battle,
    };
    Ok(check(&kit, from).into_iter().map(|f| f.key).collect())
}

impl TerrainTool {
    fn map_before(&mut self, e: &Editor, d: &MapDocument) -> Before {
        let MapSource::Kit(dir) = &d.source else { return Before::No };
        if map_kind(&d.name).0 == MapKind::Campaign {
            return Before::No;
        }

        let projects = e.settings_ref().kit_projects_dir().join("raw_data");
        let kit = kit_roots(e).into_iter().find(|r| *r != projects && kit_map_dir(r, &d.name).join("tile_map.png").is_file());
        let Some(raw) = kit else { return Before::No };
        if *dir == kit_map_dir(&raw, &d.name) && !d.modified() {
            return Before::Itself;
        }

        match self.inputs(e, &d.name) {
            Ok(i) => Before::Kit(Box::new(OpenInputs { raw, ..i })),
            Err(err) => {
                log::warn(format!("terrain check: the Assembly Kit's {} is not checked: {err}", d.name));
                Before::No
            }
        }
    }

    /// Starts the checks of the shown map; `follow_checks` takes what they find.
    pub(crate) fn start_checks(&mut self, e: &mut Editor) -> Result<String, String> {
        if self.checks.busy() {
            return Err("the map is being checked already".to_owned());
        }

        if self.refill.busy() || self.refill_wanted {
            return Err("the map's tiles are being chosen again: wait for them".to_owned());
        }

        self.give_rules(e);
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let (roots, files) = (kit_roots(e), e.files());
        let of: For = (d.name.clone(), files.as_ref().map_or(0, |f| f.mount_id()), roots.clone());
        let kept = self.checks.kept.clone().filter(|k| k.of == of && k.battles.is_ok());
        let before = if kept.as_ref().is_some_and(|k| k.before.is_some()) { Before::No } else { self.map_before(e, d) };
        let (subject, moment) = (Subject::of(d), Moment::of(self.shown, d));
        let (game, install) = (e.game(), e.settings_ref().game_dir());
        let worker = Worker::spawn("terrain check", move || {
            let read = || {
                if !subject.battle || subject.model.as_ref().is_none_or(|m| m.built) {
                    return Ok(Arc::default());
                }

                let source = CampaignSource::open(files.clone().ok_or("no game files")?, game, install.clone())?;
                Battles::read(&source, map_kind(&of.0).1, (subject.placed.width, subject.placed.height)).map(Arc::new)
            };
            let mut kept = match kept {
                Some(k) => k,
                None => Kept { battles: read(), before: None, of: of.clone() },
            };
            let from = Sources { roots, files, battles: kept.battles.clone() };
            let mut found = check(&subject, &from);
            match &before {
                Before::Itself => kept.before = Some(Arc::new(found.iter().map(|f| f.key.clone()).collect())),
                Before::Kit(i) => match findings_before(i, &subject, &from) {
                    Ok(keys) => kept.before = Some(Arc::new(keys)),
                    Err(err) => log::warn(format!("terrain check: the Assembly Kit's own {} is not checked: {err}", i.name)),
                },
                Before::No => {}
            }

            if let Some(keys) = &kept.before {
                mark_own(&mut found, keys);
            }

            (found, kept)
        });
        self.checks.job = Some(Job { of: moment, worker });
        Ok("checking the map...".to_owned())
    }

    /// Takes the findings in when the checks are done.
    pub(crate) fn follow_checks(&mut self, e: &mut Editor) {
        if self.checks.done.as_ref().is_some_and(|m| m.doc != self.shown) {
            self.checks.done = None;
            self.checks.findings.clear();
        }

        let Some(job) = &self.checks.job else { return };
        let done = job.worker.poll();
        if matches!(done, Poll::Running) {
            return;
        }

        let Some(job) = self.checks.job.take() else { return };
        let Poll::Done((found, kept)) = done else {
            return e.status("Terrain: the check stopped (see the log)", true);
        };
        self.checks.kept = Some(kept);
        if job.of.doc != self.shown {
            return;
        }

        self.checks.findings = found;
        self.check_campaign(e);
        self.checks.done = Some(job.of);
        e.status(&format!("Terrain check: {}", self.checks.said()), false);
    }

    /// The checks of a campaign's armies, settlements and factions: from what their panels hold.
    fn check_campaign(&mut self, e: &Editor) {
        let places = self.figures.places();
        let shown = self.armies.shown(e, self.shown);
        let found = [
            self.armies.check(e, self.shown, places.as_deref()),
            self.settlements.check(e, self.shown, shown.as_deref(), places.as_deref()),
            self.factions.check(e, self.shown, shown.as_deref(), &self.armies.lists.clone()),
        ];
        for (error, text, hex) in found.into_iter().flatten() {
            let cell = hex.zip(self.view.frame()).zip(places.as_ref()).map(|((hex, f), p)| {
                let (grid, at) = (p.grid(), p.grid().centre(hex));
                let (w, h) = (f64::from(f.map.width), f64::from(f.map.height));
                ((at.0 / grid.world.0 * w) as i32, ((1.0 - at.1 / grid.world.1) * h) as i32)
            });
            self.checks.findings.push(Finding::new(if error { Severity::Error } else { Severity::Warning }, text, cell));
        }
    }

    pub(crate) fn draw_checks(&mut self, e: &mut Editor) {
        gui::separator_text("Check");
        let tip = "Colours in no database, cells no tile fits, explicit tiles, tiles in no kit; a battle map's settlements, battle areas and \
                   custom battles; a campaign's land, sea, roads, armies and navies";
        let ready = !self.checks.busy() && !self.refill.busy() && !self.refill_wanted;
        if styled::wide_button("Check the map", gui::content_region_avail().x, ready, tip) {
            let said = self.start_checks(e);
            crate::armies::Armies::say(e, said);
        }

        if self.checks.busy() {
            gui::spinner(gui::text_line_height() * 0.4, 2.0, theme::dim());
            gui::same_line();
            gui::text_disabled("Checking the map...");
        }

        let Some(done) = &self.checks.done else { return };
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown).filter(|_| done.doc == self.shown) else { return };
        if !done.still(d) {
            push_colour(theme::dim());
            gui::text_wrapped("The map has changed since it was checked.");
            gui::pop_style_color(1);
        }

        let findings = &self.checks.findings;
        let own = findings.iter().filter(|f| f.own).count();
        let mut go = None;
        if own == findings.len() {
            gui::text_disabled(if own == 0 { "Nothing found." } else { "Nothing new found." });
        }

        for (i, f) in findings.iter().enumerate().filter(|(_, f)| !f.own) {
            go = draw_finding(i, f).or(go);
        }

        if own > 0 {
            let open = gui::collapsing_header(&format!("In the Assembly Kit's own map ({own})###own_findings"), 0);
            if gui::is_item_hovered() {
                gui::set_tooltip("The map had these before the project's edits: the game ships with them");
            }

            if open {
                for (i, f) in findings.iter().enumerate().filter(|(_, f)| f.own) {
                    go = draw_finding(i, f).or(go);
                }
            }
        }

        if let Some(at) = go {
            self.look_at_cell(e, at);
        }
    }
}

fn push_colour(c: [f32; 4]) {
    gui::push_style_color(gui::COL_TEXT, gui::v4(c[0], c[1], c[2], c[3]));
}

/// A finding, its whole text over as many lines as it takes; the cell to go to when it is clicked.
fn draw_finding(i: usize, f: &Finding) -> Option<(i32, i32)> {
    let at = gui::cursor_screen_pos();
    let height = gui::calc_text_size_wrapped(&f.text, gui::content_region_avail().x).y;
    gui::push_id_int(i as i32);
    let mut clicked = false;
    if f.cell.is_some() {
        clicked = gui::selectable_sized("##finding", false, 0, gui::v2(0.0, height));
        if gui::is_item_hovered() {
            gui::set_tooltip("Click to go there");
        }

        gui::set_cursor_screen_pos(at);
    }

    push_colour(if f.severity == Severity::Error { theme::error() } else { theme::warning() });
    gui::text_wrapped(&f.text);
    gui::pop_style_color(1);
    gui::pop_id();
    f.cell.filter(|_| clicked)
}
