//! The changelog (the repository's CHANGELOG.md, built into the editor): its versions' sections, read from the few Markdown forms it uses.
//! A section starts at `## [X.Y.Z] - date` (a heading whose first word, brackets taken off, is not a version, `## [Unreleased]`, is skipped
//! with what it holds); inside it, `### ` headings, `- ` items (nested by two spaces, their wrapped lines joined) and paragraphs. An item
//! starting with `**Lead**:` keeps its lead apart (the editor highlights it); other inline `**bold**` and `` `code` `` lose their marks.

use semver::Version;

/// One version's part of the changelog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub version: Version,

    /// What follows the version on its heading (`2026-11-30`), empty when nothing does.
    pub date: String,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// A `### ` heading (Added, Changed, Fixed).
    Heading(String),

    /// A list item, `depth` 0 at the margin; `lead` its `**Lead**:` (empty without one), `text` the rest.
    Item {
        depth: usize,
        lead: String,
        text: String,
    },
    Paragraph(String),
}

/// The sections of a changelog's text, in the file's order (newest first).
pub fn parse(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();

    // Inside a section whose heading is a version (false before the first one, and inside `[Unreleased]`).
    let mut inside = false;

    // The block being read gets the next lines that continue it (a wrapped item or paragraph); a blank line or a new block ends it.
    let mut open = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(heading) = line.strip_prefix("## ") {
            let mut words = heading.trim().splitn(2, char::is_whitespace);
            let first = words.next().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
            let date = words.next().unwrap_or_default().trim().trim_start_matches(['-', '\u{2013}', '\u{2014}']).trim();
            inside = match Version::parse(first) {
                Ok(version) => {
                    sections.push(Section { version, date: date.to_owned(), blocks: Vec::new() });
                    true
                }

                Err(_) => false,
            };

            open = false;
            continue;
        }

        if line.starts_with("# ") {
            inside = false;
            open = false;
            continue;
        }

        let Some(section) = sections.last_mut().filter(|_| inside) else { continue };
        if trimmed.is_empty() {
            open = false;
            continue;
        }

        if let Some(heading) = line.strip_prefix("### ") {
            section.blocks.push(Block::Heading(plain(heading.trim())));
            open = false;
            continue;
        }

        let indent = line.len() - line.trim_start().len();
        if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let (lead, text) = split_lead(item.trim());
            section.blocks.push(Block::Item { depth: indent / 2, lead, text });
            open = true;
            continue;
        }

        match section.blocks.last_mut() {
            Some(Block::Item { text, .. } | Block::Paragraph(text)) if open => {
                text.push(' ');
                text.push_str(&plain(trimmed));
            }

            _ => {
                section.blocks.push(Block::Paragraph(plain(trimmed)));
                open = true;
            }
        }
    }

    sections
}

/// An item's `**Lead**:` (or `**Lead**`) and the rest, both plain; no lead: empty.
fn split_lead(item: &str) -> (String, String) {
    let lead = item.strip_prefix("**").and_then(|rest| rest.split_once("**"));
    match lead {
        Some((lead, rest)) => (plain(lead), plain(rest.trim_start_matches(':').trim())),
        None => (String::new(), plain(item)),
    }
}

/// `s` without the inline marks: `**bold**`, `__bold__` and `` `code` `` (the marks taken off, the text kept), and a link's text for
/// `[text](url)`.
pub fn plain(s: &str) -> String {
    let s = s.replace("**", "").replace("__", "").replace('`', "");
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| after[close + 2..].find(')').map(|end| (close, close + 2 + end)));
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }

            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }

    out.push_str(rest);
    out
}

/// The sections above `after` (none: every one) up to `upto`, newest first: what changed from one version to the next. A pre-release of
/// `upto` (a nightly, a beta) does not reach the section of its version, released later.
pub fn between<'a>(sections: &'a [Section], after: Option<&Version>, upto: &Version) -> Vec<&'a Section> {
    sections.iter().filter(|s| &s.version <= upto && after.is_none_or(|a| &s.version > a)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# Changelog

Intro text.

## [Unreleased]

- Not yet.

## [0.2.0] - 2027-01-02

### Added

- **Lead**: one **thing**, wrapped
  over two lines.
  - A nested `item`.

### Fixed

- A [link](https://example.com) fix.

## [0.1.0] - 2026-11-28

The first release.

- Everything.
";

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn parses_the_sections() {
        let sections = parse(TEXT);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].version, v("0.2.0"));
        assert_eq!(sections[0].date, "2027-01-02");
        assert_eq!(
            sections[0].blocks,
            vec![
                Block::Heading("Added".to_owned()),
                Block::Item { depth: 0, lead: "Lead".to_owned(), text: "one thing, wrapped over two lines.".to_owned() },
                Block::Item { depth: 1, lead: String::new(), text: "A nested item.".to_owned() },
                Block::Heading("Fixed".to_owned()),
                Block::Item { depth: 0, lead: String::new(), text: "A link fix.".to_owned() },
            ]
        );

        assert_eq!(
            sections[1].blocks,
            vec![
                Block::Paragraph("The first release.".to_owned()),
                Block::Item { depth: 0, lead: String::new(), text: "Everything.".to_owned() }
            ]
        );
    }

    #[test]
    fn between_versions() {
        let sections = parse(TEXT);
        let versions = |after: Option<&str>, upto: &str| {
            between(&sections, after.map(v).as_ref(), &v(upto)).iter().map(|s| s.version.to_string()).collect::<Vec<_>>()
        };

        assert_eq!(versions(Some("0.1.0"), "0.2.0"), ["0.2.0"]);
        assert_eq!(versions(None, "0.2.0"), ["0.2.0", "0.1.0"]);
        assert_eq!(versions(Some("0.1.0"), "0.2.0-nightly.20270101"), Vec::<String>::new());
        assert_eq!(versions(Some("0.2.0"), "0.2.0"), Vec::<String>::new());
    }

    #[test]
    fn the_repository_changelog_parses() {
        let sections = parse(include_str!("../../../CHANGELOG.md"));
        assert!(sections.len() >= 2);

        // A nightly's version is the next release's, written before its section.
        let current = crate::current_version();
        assert!(
            !current.pre.is_empty() || sections.iter().any(|s| s.version == current),
            "CHANGELOG.md has no section for the workspace version"
        );
    }
}
