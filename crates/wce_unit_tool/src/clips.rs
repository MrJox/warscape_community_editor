//! Imported animations on the unit: one dropped on a soldier is played at once; then the user may have the unit play it for one of its
//! actions (a slot of its animation table), the likeliest first. The unit gets animations of its own for that, in the project's loose
//! folder: a table `wce_<unit>`, which is a copy of the unit's with a copy of the one fragment that has the action, and the `land_units`
//! row that names it. No other unit's change.

use std::path::Path;

use wce_editor::editor::Editor;
use wce_editor::tool::UseAt;
use wce_formats::anim::{Animation, Tracks};
use wce_formats::anim_tables::{FragmentEntry, table_text, with_clip};
pub(super) use wce_render::unit_animation::FILE_SLOT as FILE;
use wce_render::unit_catalog::UnitCatalog;

use super::{UnitTool, file_name};
use crate::db::{ANIMATION_TABLES, LooksTables};

/// Before the id of an action.
const ACTION: &str = "action ";

const TABLE_FOLDER: &str = "animations/animation_tables";
const FRAGMENTS: &str = "animations/animation_fragments";

/// The name of a unit's own table, by its `land_units` key.
fn own_table(land: &str) -> String {
    format!("wce_{}", land.to_lowercase())
}

fn table_path(own: &str) -> String {
    format!("{TABLE_FOLDER}/{own}_animation_tables.txt")
}

fn fragment_path(fragment: &str) -> String {
    format!("{FRAGMENTS}/{}.txt", fragment.to_lowercase())
}

/// An action as it is read: `WALK_1` is `Walk 1`.
pub(super) fn label(action: &str) -> String {
    let text = action.to_lowercase().replace('_', " ");
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// The words of a name; numbers only where they mean something (degrees, not which of several).
fn words(name: &str) -> Vec<String> {
    let all = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase);
    let counts = |w: &String| w.len() < 3 && w.bytes().all(|b| b.is_ascii_digit());
    let plain = |w: String| match w.as_str() {
        "die" | "dying" => "death".to_owned(),
        "idle" => "stand".to_owned(),
        "jog" => "run".to_owned(),
        _ => w,
    };
    all.filter(|w| !counts(w)).map(plain).collect()
}

/// How unlikely a clip of this name is for an action: the least first. `lines`: what the action has now.
fn unlikely(clip: &str, action: &str, lines: &[FragmentEntry], rides: bool) -> impl Ord + use<> {
    const USUAL: [&str; 6] = ["stand", "walk", "run", "charge", "attack", "death"];
    let stem = |f: &str| file_name(f).to_lowercase().trim_end_matches(".anim").to_owned();
    let clip = stem(clip);
    let own = action.strip_prefix("RIDER_");
    let (has, wants) = (words(&clip), words(own.unwrap_or(action)));
    let hits = wants.iter().filter(|w| has.contains(w)).count();
    let extra = if hits == 0 { usize::MAX } else { wants.len() - hits };
    let usual = wants.first().and_then(|w| USUAL.iter().position(|u| u == w)).unwrap_or(USUAL.len());
    let (name, number) = action.rsplit_once('_').and_then(|(n, k)| Some((n, k.parse::<u32>().ok()?))).unwrap_or((action, 0));
    let same = lines.iter().any(|l| stem(&l.filename) == clip);
    (!same, own.is_some() != rides, extra, std::cmp::Reverse(hits), usual, name.to_owned(), number)
}

/// If the sounds and events of a clip fit another: both take about as long.
fn as_long(old: f32, new: f32) -> bool {
    (old - new).abs() <= (old * 0.1).max(0.1)
}

fn write(loose: &Path, path: &str, text: &str) -> Result<(), String> {
    let file = loose.join(path);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }

    wce_foundation::files::write_replacing(&file, text.as_bytes()).map_err(failed)
}

impl UnitTool {
    /// Has the soldiers play a clip of the packs or the project, when it is made for their skeleton.
    fn play_clip(&mut self, e: &Editor, clip: &str) -> Result<String, String> {
        self.fits_unit(e, clip)?;
        self.slot = format!("{FILE}{clip}");
        self.time = 0.0;
        self.playing = true;
        Ok(format!("the unit plays {}", file_name(clip)))
    }

    /// If a clip is made for the soldiers' skeleton.
    fn fits_unit(&self, e: &Editor, clip: &str) -> Result<(), String> {
        let bytes = e.vfs().and_then(|v| v.read(clip).ok()).ok_or_else(|| format!("{clip} isn't there"))?;
        let (made_for, _) = Tracks::read(&bytes).ok_or_else(|| format!("{clip} does not read"))?;
        let model = self.models.first().ok_or("the unit is still loading")?;
        let theirs = &model.man.set.skeleton;
        if theirs.eq_ignore_ascii_case(&made_for) {
            return Ok(());
        }

        if model.mount.as_ref().is_some_and(|m| m.set.skeleton.eq_ignore_ascii_case(&made_for)) {
            return Err(format!("it is an animation of the unit's mount ({made_for}), which can't be shown or given to it here yet"));
        }

        Err(format!("it was made for the skeleton {made_for}, and this unit's soldiers have {theirs}"))
    }

    /// The skeleton of the soldiers.
    pub(super) fn skeleton(&self) -> String {
        self.models.first().map(|m| m.man.set.skeleton.clone()).unwrap_or_default()
    }

    /// The unit's actions, the likeliest for a clip first: the one that has a clip of its name, then those that are called as it is.
    pub(super) fn clip_places(&self, clip: &str) -> Vec<(String, String)> {
        let Some(set) = self.models.first().map(|m| &m.man.set) else { return vec![] };
        let mut found: Vec<_> = set.actions().map(|(action, lines)| (unlikely(clip, action, lines, set.rides), action)).collect();
        found.sort();
        found.into_iter().map(|(_, action)| (format!("{ACTION}{action}"), label(action))).collect()
    }

    pub(super) fn use_clip(&mut self, e: &mut Editor, clip: &str, at: &UseAt) -> Result<String, String> {
        match at {
            UseAt::Place(id) if id.starts_with(ACTION) => self.give_clip(e, clip, &id[ACTION.len()..]),
            _ => self.play_clip(e, clip),
        }
    }

    /// The unit's `land_units` key, and those of the other units whose men it is of.
    fn land(&self, c: &UnitCatalog) -> Result<(String, Vec<String>), String> {
        let land = c.land_units.get(&self.unit).ok_or("the unit has no land_units row")?.land.clone();
        let mut others: Vec<String> =
            c.land_units.iter().filter(|(k, l)| l.land == land && **k != self.unit && **k != land).map(|(k, _)| k.clone()).collect();
        others.sort();
        Ok((land, others))
    }

    /// If the project gives the unit animations of its own.
    pub(super) fn has_own_clips(&self) -> bool {
        let land = self.catalog.as_ref().and_then(|c| c.land_units.get(&self.unit));
        land.is_some_and(|l| l.man_animation == own_table(&l.land))
    }

    /// Has the unit play a clip for one of its actions, in the place of all the action has.
    pub(super) fn give_clip(&mut self, e: &mut Editor, clip: &str, action: &str) -> Result<String, String> {
        self.fits_unit(e, clip)?;
        let (Some(vfs), Some(schema), Some(c)) = (e.vfs().cloned(), self.schema.clone(), self.catalog.clone()) else {
            return Err("the unit tables aren't read yet".to_owned());
        };
        let (land, others) = self.land(&c)?;
        let own = own_table(&land);
        let named = &c.land_units[&self.unit].man_animation;
        let mut table = c.tables.get(named).cloned().ok_or_else(|| format!("no animation table '{named}'"))?;
        let set = self.models.first().map(|m| &m.man.set).ok_or("the unit is still loading")?;
        let fragment = set.fragment_of(action).ok_or_else(|| format!("the unit has no action {action}"))?.to_owned();

        // The clip in the action's place, in a fragment of the unit's own.
        let read = |p: &str| vfs.read(p).ok();
        let bytes = read(&fragment_path(&fragment)).ok_or_else(|| format!("{} isn't there", fragment_path(&fragment)))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{fragment} is no plain text"))?;
        let length = |p: &str| Some(Animation::decode(&read(&wce_vfs::normalize(p))?, usize::MAX)?.duration());
        let mut note = String::new();
        let new = with_clip(&text, action, |old| {
            let (was, is) = (length(&old.filename), length(clip).unwrap_or_default());
            let told = !old.metadata.is_empty() || !old.metadata_sound.is_empty();
            if !told || was.is_some_and(|was| as_long(was, is)) {
                return [clip.to_owned(), old.metadata.clone(), old.metadata_sound.clone()];
            }

            let was = was.map_or_else(|| "it can't be read".to_owned(), |was| format!("it takes {was:.1} s, this one {is:.1} s"));
            note = format!(". The sounds and events of the old one are left out: {was}");
            [clip.to_owned(), String::new(), String::new()]
        });
        let new = new.ok_or_else(|| format!("{fragment} has no clip for {action}"))?;
        let mine = format!("{own}_");
        let copy = if fragment.starts_with(&mine) { fragment.clone() } else { format!("{mine}{fragment}") };
        table.fragments.iter_mut().filter(|f| **f == fragment).for_each(|f| f.clone_from(&copy));
        table.name.clone_from(&own);

        // The row last: until it is there, nothing uses the files.
        let loose = e.loose_dir();
        let mut rows = LooksTables::load(&vfs, &schema, &loose, &ANIMATION_TABLES)?;
        let units = rows.table_mut("land_units");
        let row = units.row(&[("key", &land)]).ok_or("the unit has no land_units row")?;
        units.set(&row, &[("man_animation", &own)])?;
        let mut changed = vec![fragment_path(&copy), table_path(&own)];
        write(&loose, &changed[0], &new)?;
        write(&loose, &changed[1], &table_text(&table))?;
        changed.extend(rows.save(e.game().key, &loose)?);
        self.slot = action.to_owned();
        self.playing = true;
        self.reload_tables(e, &changed);
        if !others.is_empty() {
            note += &format!(". So do the units with the same men: {}", others.join(", "));
        }

        Ok(format!("{} plays {} for {} now{note}", self.unit, file_name(clip), label(action)))
    }

    /// Gives the unit the game's animations back: the project's row and files for it go; the clips stay.
    pub(super) fn drop_own_clips(&mut self, e: &mut Editor) -> Result<String, String> {
        let (Some(vfs), Some(schema), Some(c)) = (e.vfs().cloned(), self.schema.clone(), self.catalog.clone()) else {
            return Err("the unit tables aren't read yet".to_owned());
        };
        if !self.has_own_clips() {
            return Err("the unit has the game's animations".to_owned());
        }

        let (land, _) = self.land(&c)?;
        let own = own_table(&land);
        let loose = e.loose_dir();
        let mut rows = LooksTables::load(&vfs, &schema, &loose, &ANIMATION_TABLES)?;
        rows.table_mut("land_units").remove(&[("key", &land), ("man_animation", &own)]);
        let mut changed = rows.save(e.game().key, &loose)?;
        let mine = format!("{own}_");
        let fragments = c.tables.get(&own).map(|t| t.fragments.clone()).unwrap_or_default();
        let files = fragments.iter().filter(|f| f.starts_with(&mine)).map(|f| fragment_path(f)).chain([table_path(&own)]);
        for path in files {
            match std::fs::remove_file(loose.join(&path)) {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(format!("{path}: {why}")),
                _ => changed.push(path),
            }
        }

        self.reload_tables(e, &changed);
        Ok(format!("{} has the game's animations again", self.unit))
    }

    /// Clips and what names them changed: the soldiers are made again.
    pub(super) fn forget_clips(&mut self, e: &Editor, paths: &[String]) {
        if paths.iter().any(|p| p.starts_with("animations/")) {
            self.models_for = None;
            self.failed.clear();
            let shown = self.slot.strip_prefix(FILE);
            if shown.is_some_and(|clip| paths.iter().any(|p| p == clip) && e.vfs().is_none_or(|v| v.owner(clip).is_none())) {
                self.slot.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_is_first_for_the_action_it_is_called_as() {
        let actions = [
            "ATTACK_1",
            "DEATH_1",
            "RIDER_WALK",
            "RUN_1",
            "STAND",
            "TURN_LEFT_180",
            "TURN_LEFT_90",
            "WALK_1",
            "WALK_10",
            "WALK_2",
            "WALK_TO_STAND",
        ];
        let first = |clip: &str, rides: bool| {
            let mut all = actions.map(|a| (unlikely(clip, a, &[], rides), a));
            all.sort();
            all.map(|(_, a)| a)
        };
        assert_eq!(first("animations/x/sws_walk_197_cm.anim", false)[..4], ["WALK_1", "WALK_2", "WALK_10", "WALK_TO_STAND"]);
        assert_eq!(first("sws_turn_left_180.anim", false)[0], "TURN_LEFT_180");
        assert_eq!(first("walk_to_stand.anim", false)[0], "WALK_TO_STAND");
        assert_eq!(first("My Dying Man.anim", false)[0], "DEATH_1");
        assert_eq!(first("walk.anim", true)[0], "RIDER_WALK");
        assert_eq!(first("new.anim", false)[..3], ["STAND", "WALK_1", "WALK_2"], "nothing told: the usual ones");
        let lines = [FragmentEntry { filename: "animations/a/New.anim".to_owned(), ..FragmentEntry::default() }];
        assert!(unlikely("b/new.anim", "ATTACK_1", &lines, false) < unlikely("b/new.anim", "STAND", &[], false));
        assert_eq!((label("WALK_1"), label("RIDER_STAND")), ("Walk 1".to_owned(), "Rider stand".to_owned()));
    }

    #[test]
    fn sounds_are_kept_for_clips_as_long() {
        assert!(as_long(2.0, 2.15) && as_long(0.5, 0.58) && !as_long(2.0, 2.5) && !as_long(1.0, 0.5));
    }
}
