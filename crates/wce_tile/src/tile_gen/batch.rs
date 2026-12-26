//! The tile generator's batch (docs/plans/tile_generator.md, Phase 9) without the editor: which tiles of the chosen tile sets it
//! generates and which it skips, the review sheet of a tile's new variations, and taking back the variations a review rejects.

use std::path::{Path, PathBuf};

use wce_formats::pixel_font;
use wce_formats::tile_entry::TileEntry;
use wce_formats::tile_index::TileIndexEntry;

use super::profile::Profiles;
use super::record;

/// A tile the batch generates: its entry, its tile set's profile, and the variation it is generated from (the first whose files are
/// there; the caller finds it, [`plan`] says the first).
#[derive(Clone, Debug)]
pub struct Pick {
    pub entry: TileIndexEntry,
    pub profile: String,
    pub variation: usize,
}

/// The batch's tiles, and the tiles of its sets it leaves (their names and why).
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub tiles: Vec<Pick>,
    pub skipped: Vec<(String, String)>,
}

/// The battle tiles of the chosen tile sets (`entries`: the databases' entries, the first of a name winning, so the projects' before the
/// kits'), by set and name. A 1x1 tile (a set's filler, too small to generate) and a tile of a set no profile covers are skipped.
#[must_use]
pub fn plan(entries: &[TileIndexEntry], sets: &[String], profiles: &Profiles) -> Plan {
    let mut seen = std::collections::HashSet::new();
    let mut found = entries
        .iter()
        .filter(|t| t.kind == "battle" && sets.iter().any(|s| s.eq_ignore_ascii_case(&t.tile_set)) && seen.insert(t.name.to_lowercase()))
        .collect::<Vec<_>>();
    found.sort_by(|a, b| (a.tile_set.to_lowercase(), &a.name).cmp(&(b.tile_set.to_lowercase(), &b.name)));

    let mut plan = Plan::default();
    for t in found {
        if t.width <= 1 && t.height <= 1 {
            plan.skipped.push((t.name.clone(), "a 1x1 tile".to_owned()));
        } else if let Some(p) = profiles.for_tile_set(&t.tile_set) {
            plan.tiles.push(Pick { entry: t.clone(), profile: p.name.clone(), variation: 0 });
        } else {
            plan.skipped.push((t.name.clone(), format!("no profile covers the tile set {}", t.tile_set)));
        }
    }

    plan
}

/// A picture, RGBA with its rows top to bottom.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A row of a review sheet: a variation's label and its views, side by side.
#[derive(Clone, Debug, Default)]
pub struct SheetRow {
    pub label: String,
    pub views: Vec<Picture>,
}

/// The label font's dot, pixels.
const CELL: u32 = 2;
const PAD: u32 = 8;
const BACKGROUND: [u8; 4] = [28, 28, 30, 255];
const TEXT: [u8; 4] = [235, 235, 235, 255];

/// A tile's review sheet: its title above, then a row per variation (its label over its views).
#[must_use]
pub fn sheet(title: &str, rows: &[SheetRow]) -> Picture {
    let line = 7 * CELL + PAD;
    let row_w = |r: &SheetRow| r.views.iter().map(|v| v.width + PAD).sum::<u32>() + PAD;
    let row_h = |r: &SheetRow| line + r.views.iter().map(|v| v.height).max().unwrap_or(0) + PAD;
    let width = rows
        .iter()
        .map(row_w)
        .chain(rows.iter().map(|r| pixel_font::text_width(&r.label, CELL) + 2 * PAD))
        .chain([pixel_font::text_width(title, CELL) + 2 * PAD])
        .max()
        .unwrap_or(0);
    let height = PAD + line + rows.iter().map(row_h).sum::<u32>();
    let mut rgba = BACKGROUND.repeat((width * height) as usize);
    let at = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
    pixel_font::draw_text(&mut rgba, width, at(PAD), at(PAD), title, CELL, TEXT);
    let mut y = PAD + line;
    for r in rows {
        pixel_font::draw_text(&mut rgba, width, at(PAD), at(y + PAD / 2), &r.label, CELL, TEXT);
        let mut x = PAD;
        for v in &r.views {
            for row in 0..v.height.min(height.saturating_sub(y + line)) {
                let from = (row * v.width * 4) as usize;
                let to = (((y + line + row) * width + x) * 4) as usize;
                let n = (v.width.min(width.saturating_sub(x)) * 4) as usize;
                if let (Some(src), Some(dst)) = (v.rgba.get(from..from + n), rgba.get_mut(to..to + n)) {
                    dst.copy_from_slice(src);
                }
            }

            x += v.width + PAD;
        }

        y += row_h(r);
    }

    Picture { width, height, rgba }
}

/// Takes back variations a review rejected (`tile_gen reject`): each must be one the generator made (its folder has the record), in a
/// tile entry of the projects (`raw`: the projects' `raw_data`). Their folders and the entry as it was are moved to `backup`, and the
/// entry lists the rest. What was taken back.
///
/// # Errors
///
/// A variation the entry does not have or the generator did not make, none left after, or a file can't be moved or written (checked
/// before anything moves, but for the files themselves).
pub fn reject(raw: &Path, entry_xml: &Path, names: &[String], backup: &Path) -> Result<Vec<String>, String> {
    let entry = TileEntry::load(entry_xml).map_err(|e| e.to_string())?;
    let mut gone = vec![];
    for name in names {
        let Some(v) = entry.find_variation(name) else {
            let all = entry.variations().iter().map(|v| v.location.clone()).collect::<Vec<_>>().join(", ");
            return Err(format!("{} has no variation {name} (it has: {all})", entry.location()));
        };

        let folder = entry.variation_folder(raw, v);
        if !folder.join(record::FILE).is_file() {
            return Err(format!("{name} was not made by the tile generator (no {} in {})", record::FILE, folder.display()));
        }

        if !gone.iter().any(|(i, _)| *i == v) {
            gone.push((v, folder));
        }
    }

    let kept = (0..entry.variations().len())
        .filter(|i| !gone.iter().any(|(g, _)| g == i))
        .filter_map(|i| entry.variation_text(i))
        .map(|t| (t, None))
        .collect::<Vec<_>>();
    if kept.is_empty() {
        return Err(format!("{} would have no variation left", entry.location()));
    }

    std::fs::create_dir_all(backup).map_err(|e| format!("{}: {e}", backup.display()))?;
    let entry_name = entry_xml.file_name().ok_or("the entry has no file name")?;
    std::fs::copy(entry_xml, backup.join(entry_name)).map_err(|e| format!("{}: {e}", entry_xml.display()))?;
    let mut names = vec![];
    for (v, folder) in &gone {
        let name = entry.variations()[*v].location.clone();
        crate::variations::combine::move_path(folder, &backup.join(folder_name(folder)))?;
        names.push(name);
    }

    let mut entry = entry;
    entry.set_variations(&kept).map_err(|e| e.to_string())?;
    wce_foundation::files::write_replacing(entry_xml, entry.save()).map_err(|_| format!("could not write {}", entry_xml.display()))?;
    wce_formats::tile_index::TileIndex::forget_shared();
    Ok(names)
}

fn folder_name(p: &Path) -> PathBuf {
    p.file_name().map(PathBuf::from).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, set: &str, size: u32) -> TileIndexEntry {
        TileIndexEntry {
            name: name.to_owned(),
            kind: "battle".to_owned(),
            tile_set: set.to_owned(),
            width: size,
            height: size,
            ..Default::default()
        }
    }

    #[test]
    fn a_batch_takes_its_sets_tiles_once_and_skips_1x1s_and_sets_no_profile_covers() {
        let profiles = super::super::profile::parse_with(
            "[[profile]]\nname = 'p'\ntile_sets = ['farm*']\nrelief = [1.0, 2.0]\n[[profile.stage]]\nkind = 'landform'\n",
            &[],
        )
        .unwrap();
        let entries = [
            entry("farm_b", "farmland", 2),
            entry("farm_a", "farmland", 4),
            entry("farm_a", "farmland", 2),
            entry("farm_1x1", "farmland", 1),
            entry("odd", "oddland", 2),
            entry("other", "forest", 2),
        ];
        let plan = plan(&entries, &["farmland".to_owned(), "ODDLAND".to_owned()], &profiles);
        let names = plan.tiles.iter().map(|p| (p.entry.name.as_str(), p.entry.width, p.profile.as_str())).collect::<Vec<_>>();
        assert_eq!(names, [("farm_a", 4, "p"), ("farm_b", 2, "p")], "by name, the first entry of a name");
        let skipped = plan.skipped.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
        assert_eq!(skipped, ["farm_1x1", "odd"]);
    }

    #[test]
    fn a_sheet_holds_its_title_and_each_rows_label_and_views() {
        let view = |c: u8| Picture { width: 4, height: 3, rgba: [c, c, c, 255].repeat(12) };
        let rows = [SheetRow { label: "aa".to_owned(), views: vec![view(200), view(100)] }];
        let s = sheet("t", &rows);
        assert_eq!(s.rgba.len(), (s.width * s.height * 4) as usize);
        assert_eq!(s.height, PAD + (7 * CELL + PAD) * 2 + 3 + PAD);
        // The second view's first pixel.
        let (x, y) = (PAD + 4 + PAD, PAD + (7 * CELL + PAD) * 2);
        let i = ((y * s.width + x) * 4) as usize;
        assert_eq!(&s.rgba[i..i + 4], &[100, 100, 100, 255]);
    }

    #[test]
    fn a_rejected_variation_goes_to_the_backup_and_out_of_its_entry_and_only_a_generated_one() {
        let dir = std::env::temp_dir().join(format!("wce_tile_gen_batch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let raw = dir.join("raw_data");
        let tiles = raw.join("terrain/tiles/battle/_tile_database/TILES");
        std::fs::create_dir_all(&tiles).unwrap();
        let xml = tiles.join("farm_a.xml");
        std::fs::write(
            &xml,
            "<TILE location='terrain\\tiles\\battle\\farm\\a' tile_set='farm' width='2' height='2'>\n\t<VARIATIONS>\n\t\t<VARIATION \
             location='base'/>\n\t\t<VARIATION location='aa'/>\n\t\t<VARIATION location='ab'/>\n\t</VARIATIONS>\n</TILE>\n",
        )
        .unwrap();
        let folder = |v: &str| raw.join("terrain/tiles/battle/farm/a").join(v);
        for v in ["base", "aa", "ab"] {
            std::fs::create_dir_all(folder(v)).unwrap();
            std::fs::write(folder(v).join("tile.wce"), "x").unwrap();
        }

        std::fs::write(folder("aa").join(record::FILE), "x").unwrap();
        std::fs::write(folder("ab").join(record::FILE), "x").unwrap();
        let backup = dir.join("backup");
        let err = reject(&raw, &xml, &["aa".to_owned(), "base".to_owned()], &backup).unwrap_err();
        assert!(err.contains("not made by the tile generator"), "{err}");
        assert!(folder("aa").is_dir() && !backup.exists(), "nothing moves when one can't go");

        let gone = reject(&raw, &xml, &["aa".to_owned()], &backup).unwrap();
        assert_eq!(gone, ["aa"]);
        assert!(!folder("aa").exists() && backup.join("aa").join(record::FILE).is_file() && backup.join("farm_a.xml").is_file());
        let left = TileEntry::load(&xml).unwrap().variations().iter().map(|v| v.location.clone()).collect::<Vec<_>>();
        assert_eq!(left, ["base", "ab"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
