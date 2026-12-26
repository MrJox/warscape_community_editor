//! The changelog window (Help > Changelog, the Update Manager's Changelog button): the repository's CHANGELOG.md, built into the editor,
//! drawn as headings and lists. A start with a newer version than the last one seen (`UpdateSettings::changelog_seen`) opens it on the
//! versions' sections in between once: what the update brought.

use wce_foundation::log;
use wce_updater::Version;
use wce_updater::changelog::{self, Block, Section};

use crate::editor::Editor;
use crate::{gui, icons, theme};

const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

const TITLE: &str = "Changelog";

#[derive(Default)]
pub(crate) struct Changelog {
    /// The window is shown.
    open: bool,

    /// Parsed when first shown.
    sections: Option<Vec<Section>>,

    /// Opened by an update: the version updated from (none: from a version before the changelog was kept), and the window shows only the
    /// sections after it until "All versions".
    updated_from: Option<Option<Version>>,
}

impl Changelog {
    /// The window is shown.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    fn sections(&mut self) -> &[Section] {
        self.sections.get_or_insert_with(|| changelog::parse(CHANGELOG))
    }
}

impl Editor {
    /// Shows the changelog: every version (`updated` false), or the versions an update brought (the settings' last one seen up to this one).
    pub(crate) fn show_changelog(&mut self, updated: bool) {
        let from = updated.then(|| Version::parse(&self.settings_ref().updates.changelog_seen).ok());
        self.changelog.open = true;
        self.changelog.updated_from = from;
    }

    /// An interactive start: a version newer than the last one seen shows what changed since (a first run only takes note of the version).
    /// With no version seen yet (settings from before the changelog), the running version's section alone.
    pub(crate) fn changelog_at_start(&mut self) {
        let current = wce_updater::current_version();
        let seen = &self.settings_ref().updates.changelog_seen;
        let seen = if seen.is_empty() { None } else { Version::parse(seen).ok() };
        if seen.as_ref().is_some_and(|s| *s >= current) {
            return;
        }

        if !self.first_run {
            let sections = self.changelog.sections();
            let new = match &seen {
                Some(seen) => !changelog::between(sections, Some(seen), &current).is_empty(),
                None => sections.iter().any(|s| s.version <= current),
            };

            if new {
                log::info(format!("Changelog: shown for {current}"));
                self.show_changelog(true);
            }
        }

        // Shown once: the next start is quiet.
        self.settings().updates.changelog_seen = current.to_string();
        self.save_settings();
    }

    pub(crate) fn draw_changelog(&mut self) {
        if !self.changelog.open {
            return;
        }

        gui::open_popup(TITLE);
        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5), gui::COND_APPEARING, gui::v2(0.5, 0.5));
        // Resizable: its size when it opens, then the user's.
        let size = gui::v2(760.0_f32.min(vp.Size.x * 0.9), (vp.Size.y * 0.7).clamp(320.0, 720.0));
        gui::set_next_window_size(size, gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(TITLE, Some(&mut open), 0) {
            // The title bar's X closes the popup and returns false: the window is done with, or the next frame opens it again.
            if !open {
                self.changelog.open = false;
                self.changelog.updated_from = None;
            }

            return;
        }

        let current = wce_updater::current_version();
        let updated_from = self.changelog.updated_from.clone();
        if let Some(from) = &updated_from {
            let what = match from {
                Some(from) => format!("{}  Updated from version {from} to {current}. What changed:", icons::SPARKLES),
                None => format!("{}  This is version {current}. What changed:", icons::SPARKLES),
            };

            gui::text(&what);
            gui::spacing();
        }

        let sections = self.changelog.sections();
        let shown = match &updated_from {
            Some(Some(from)) => changelog::between(sections, Some(from), &current),
            // From a version before the changelog was kept: the running version's section (the newest up to it).
            Some(None) => changelog::between(sections, None, &current).into_iter().take(1).collect(),
            None => sections.iter().collect(),
        };

        // The list takes the window's height but for the buttons' row.
        let footer = gui::frame_height_with_spacing() + gui::item_spacing().y;
        gui::begin_child("##changelog", gui::v2(0.0, -footer), gui::CHILD_BORDERS, 0);
        for (i, section) in shown.into_iter().enumerate() {
            if i > 0 {
                gui::spacing();
            }

            draw_section(section);
        }

        gui::end_child();

        gui::spacing();
        let mut all = false;
        if updated_from.is_some() {
            all = gui::button(&format!("{}  All versions", icons::HISTORY));
            gui::same_line();
        }

        let close = gui::button("Close") || !open;
        if all {
            self.changelog.updated_from = None;
        }

        if close {
            gui::close_current_popup();
            self.changelog.open = false;
            self.changelog.updated_from = None;
        }

        gui::end_popup();
    }
}

fn draw_section(section: &Section) {
    let title = if section.date.is_empty() {
        format!("Version {}", section.version)
    } else {
        format!("Version {}  ({})", section.version, section.date)
    };

    gui::separator_text(&title);
    for block in &section.blocks {
        match block {
            Block::Heading(h) => {
                gui::spacing();
                let (icon, colour) = match h.as_str() {
                    "Added" => (icons::PLUS, theme::success()),
                    "Fixed" => (icons::CHECK, theme::modified()),
                    "Changed" => (icons::PENCIL, theme::text()),
                    _ => ("", theme::text()),
                };

                gui::text_colored(colour, &format!("{icon}  {h}"));
            }

            Block::Item { depth, lead, text } => {
                for _ in 0..*depth {
                    gui::indent(0.0);
                }

                // The lead in the highlight colour, the rest after it; a group so that wrapped lines start under the lead, not the bullet.
                gui::bullet();
                gui::begin_group();
                if !lead.is_empty() {
                    gui::text_colored(theme::palette().highlight, &format!("{lead}:"));
                    gui::same_line();
                }

                gui::text_wrapped(text);
                gui::end_group();
                for _ in 0..*depth {
                    gui::unindent(0.0);
                }
            }

            Block::Paragraph(p) => gui::text_wrapped(p),
        }
    }
}
