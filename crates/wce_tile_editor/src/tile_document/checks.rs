//! The tile's check pass: what the export or the game will not take, every check in one report. It runs when the tile opens (the Tile
//! tool's), at every save (the save goes ahead: the problems are fixed after it, nothing is lost to a refused save) and when the Tile
//! panel's Problems section asks (its Check button, `tile_check`); never while editing. The report stays with the document until the next pass: after an edit it is stale, not
//! made again.
//!
//! The checks, in the report's order: the height map's size against the tile's entry (`TileProject::height_map_size_problem`), TEd's scene integrity errors (`Tile::integrity_errors`), the tile's links (`link_problems`), the
//! rivers against their link targets, their water and, in a map context, the neighbours' rivers at the seams (`river_links.rs`,
//! `river_checks.rs`), the manual trees BOB leaves out (`trees_outside_exclusions`), the bridges and wall walks (`Tile::check_platforms`)
//! and the AI hints (`ai_hint_checks.rs`).

use wce_editor_core::command::History;

use super::TileDocument;
use super::bridges::BridgeReport;
use super::river_links::{NeighbourEnd, RiverFix};

/// Which check found a problem; the report's groups, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckKind {
    Maps,
    Integrity,
    Links,
    Rivers,
    Trees,
    Platforms,
    AiHints,
}

impl CheckKind {
    pub const ALL: [CheckKind; 7] = [Self::Maps, Self::Integrity, Self::Links, Self::Rivers, Self::Trees, Self::Platforms, Self::AiHints];

    /// Its name in the log and the panel.
    pub fn label(self) -> &'static str {
        match self {
            Self::Maps => "terrain maps",
            Self::Integrity => "scene integrity",
            Self::Links => "tile links",
            Self::Rivers => "rivers",
            Self::Trees => "trees",
            Self::Platforms => "platforms",
            Self::AiHints => "AI hints",
        }
    }
}

/// What a problem's row picks.
#[derive(Clone, Debug, PartialEq)]
pub enum CheckPick {
    None,
    /// Selects the elements and frames them.
    Elems(Vec<usize>),
    /// Picks the link in the Tile links section (a target or a link rule, its index).
    Link {
        target: bool,
        index: usize,
    },
}

#[derive(Clone, Debug)]
pub struct CheckProblem {
    pub kind: CheckKind,
    pub message: String,
    pub pick: CheckPick,
    /// A river problem's fix.
    pub fix: Option<RiverFix>,
}

/// One pass's findings.
#[derive(Clone, Debug, Default)]
pub struct CheckReport {
    /// The (history, structure) versions the tile was checked at.
    pub stamp: (u64, u64),
    pub problems: Vec<CheckProblem>,
    /// What is worth knowing and no problem: the AI hints with no effect, the bridges without a logic file (not checked).
    pub notes: Vec<String>,
    /// The platform check's counts and edges (the viewport draws them).
    pub platforms: BridgeReport,
    /// Whether the rivers were checked against a map context's neighbours.
    pub seams: bool,
}

impl CheckReport {
    pub fn of(&self, kind: CheckKind) -> impl Iterator<Item = &CheckProblem> {
        self.problems.iter().filter(move |p| p.kind == kind)
    }

    pub fn count(&self, kind: CheckKind) -> usize {
        self.of(kind).count()
    }

    /// "N problem(s): 2 rivers, 1 AI hints", or none.
    pub fn summary(&self) -> Option<String> {
        if self.problems.is_empty() {
            return None;
        }

        let parts = CheckKind::ALL
            .iter()
            .filter_map(|&k| {
                let n = self.count(k);
                (n != 0).then(|| format!("{n} {}", k.label()))
            })
            .collect::<Vec<_>>();
        Some(format!("{} problem(s): {}", self.problems.len(), parts.join(", ")))
    }
}

/// How many problems of one kind the log lists one by one; the rest are counted.
const LOGGED_PER_KIND: usize = 50;

impl TileDocument {
    /// Runs every check on the tile as it is now and keeps the report (`check_report`).
    pub fn run_checks(&mut self) -> &CheckReport {
        let mut problems = vec![];
        let mut notes = vec![];
        let push = |problems: &mut Vec<CheckProblem>, kind, message, pick| problems.push(CheckProblem { kind, message, pick, fix: None });
        if let Some(message) = self.project().height_map_size_problem() {
            push(&mut problems, CheckKind::Maps, message, CheckPick::None);
        }

        {
            let t = self.tile();
            let sc = t.tscene();
            for (el, msg) in t.integrity_errors().into_iter().chain(t.capture_reference_errors()) {
                let message = format!("{msg}   [{} '{}']", sc.type_of(el), sc.name(el));
                push(&mut problems, CheckKind::Integrity, message, CheckPick::Elems(vec![el]));
            }
        }

        for p in self.link_problems() {
            push(&mut problems, CheckKind::Links, p.message, CheckPick::Link { target: p.target, index: p.index });
        }

        let mut rivers = self.river_link_problems();
        rivers.extend(self.river_water_problems());
        let seams = self.neighbour_ends.is_some();
        if let Some(ends) = &self.neighbour_ends {
            rivers.extend(self.river_seam_problems(ends));
        }

        for p in rivers {
            let pick = p.elem.map_or(CheckPick::None, |e| CheckPick::Elems(vec![e]));
            problems.push(CheckProblem { kind: CheckKind::Rivers, message: p.message, pick, fix: p.fix });
        }

        {
            let t = self.tile();
            let sc = t.tscene();
            for el in self.trees_outside_exclusions() {
                let p = t.world_position(el);
                let message = format!(
                    "{} at ({:.0}, {:.0}): outside every vegetation exclusion polygon, the game leaves it out",
                    sc.get(el, "key").unwrap_or_default(),
                    p.x,
                    p.z
                );
                push(&mut problems, CheckKind::Trees, message, CheckPick::Elems(vec![el]));
            }
        }

        let platforms = self.tile_mut().check_platforms();
        for p in &platforms.problems {
            push(&mut problems, CheckKind::Platforms, p.message.clone(), CheckPick::Elems(p.elems.clone()));
        }

        if !platforms.unread.is_empty() {
            notes.push(format!("bridges without a logic file (not checked): {}", platforms.unread.join(", ")));
        }

        let hints = self.ai_hint_report();
        for p in hints.problems.iter() {
            let pick = p.elem.map_or(CheckPick::None, |e| CheckPick::Elems(vec![e]));
            push(&mut problems, CheckKind::AiHints, p.text.clone(), pick);
        }

        notes.extend(hints.no_effect_note());
        let stamp = (self.history.version(), self.tile().structure_version());
        self.check_report.insert(CheckReport { stamp, problems, notes, platforms, seams })
    }

    /// The last pass's report, if one has run on this document.
    pub fn check_report(&self) -> Option<&CheckReport> {
        self.check_report.as_ref()
    }

    /// Whether the tile changed since the last pass (or none has run).
    pub fn checks_stale(&self) -> bool {
        self.check_report.as_ref().is_none_or(|r| r.stamp != (self.history.version(), self.tile().structure_version()))
    }

    /// The neighbours' river ends in the map context the tile is shown in (none: no map context): the pass checks the seams against
    /// them. The tool keeps them current.
    pub fn set_neighbour_river_ends(&mut self, ends: Option<Vec<NeighbourEnd>>) {
        self.neighbour_ends = ends;
    }

    /// Runs the pass and logs it (each problem a warning, the notes as info); the warning a save's message starts with, if any.
    pub fn run_and_log_checks(&mut self) -> Option<String> {
        let title = self.tile().title();
        let r = self.run_checks();
        for kind in CheckKind::ALL {
            let n = r.count(kind);
            for p in r.of(kind).take(LOGGED_PER_KIND) {
                wce_foundation::log::warn(format!("{title}: {}: {}", kind.label(), p.message));
            }

            if n > LOGGED_PER_KIND {
                wce_foundation::log::warn(format!("{title}: {}: ... {} more", kind.label(), n - LOGGED_PER_KIND));
            }
        }

        for n in &r.notes {
            wce_foundation::log::info(format!("{title}: {n}"));
        }

        r.summary().map(|s| format!("{s} (Tile panel > Problems)"))
    }
}
