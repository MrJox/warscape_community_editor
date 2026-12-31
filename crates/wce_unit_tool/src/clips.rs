//! Imported animations on the unit: one dropped on a soldier is played at once; then the user may have the unit play it for one of its
//! actions (a slot of its animation table), the likeliest first. The unit gets animations of its own for that, in the project's loose
//! folder: a table `wce_<unit>`, which is a copy of the unit's with a copy of the one fragment that has the action, and the `land_units`
//! row that names it. No other unit's change. So with the events of an animation that are for one unit only ([`super::own_events`]).

use std::path::Path;

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_editor::pickers::{Item, item_picker_of};
use wce_editor::tool::UseAt;
use wce_formats::anim::{Animation, Tracks};
use wce_formats::anim_tables::{FragmentEntry, parse_fragment, table_text, with_clip, with_events};
use wce_import::events;
pub(super) use wce_render::unit_animation::FILE_SLOT as FILE;
use wce_render::unit_catalog::UnitCatalog;

use super::{UnitTool, file_name, own_events};
use crate::db::{ANIMATION_TABLES, LooksTables};

/// Before the id of an action.
const ACTION: &str = "action ";

const TABLE_FOLDER: &str = "animations/animation_tables";
const FRAGMENTS: &str = "animations/animation_fragments";

/// How the names of the units' own tables and fragments begin.
pub(super) const OWN: &str = "wce_";

/// The name of a unit's own table, by its `land_units` key.
fn own_table(land: &str) -> String {
    format!("{OWN}{}", land.to_lowercase())
}

/// A path as a table names it, as the files are listed.
pub(super) fn file_path(path: &str) -> String {
    wce_vfs::normalize(path).trim_start_matches('/').to_owned()
}

fn table_path(own: &str) -> String {
    format!("{TABLE_FOLDER}/{own}_animation_tables.txt")
}

pub(super) fn fragment_path(fragment: &str) -> String {
    format!("{FRAGMENTS}/{}.txt", fragment.to_lowercase())
}

/// An action as it is read: `WALK_1` is `Walk 1`.
pub(super) fn label(action: &str) -> String {
    let text = action.to_lowercase().replace('_', " ");
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// The files a line names for its events, as they are listed.
fn named(line: &FragmentEntry) -> [String; 2] {
    [file_path(&line.metadata), file_path(&line.metadata_sound)]
}

/// The `land_units` key of a unit, and the other units whose men it is of.
fn land_of(c: &UnitCatalog, unit: &str) -> Result<(String, Vec<String>), String> {
    let land = c.land_units.get(unit).ok_or("the unit has no land_units row")?.land.clone();
    let of = c.land_units.iter().filter(|(k, l)| l.land == land && *k != unit && **k != land);
    let mut others: Vec<String> = of.map(|(k, _)| k.clone()).collect();
    others.sort();
    Ok((land, others))
}

/// A unit that can have animations of its own.
pub(super) struct OwnPlace {
    pub land: String,

    /// Its table now, and the name its own has or would have.
    pub table: String,
    pub own: String,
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
        if model.man.rig.carries(&|p| e.vfs().and_then(|v| v.read(p).ok()), &made_for) {
            return Ok(());
        }

        if model.mount.as_ref().is_some_and(|m| m.set.skeleton.eq_ignore_ascii_case(&made_for)) {
            return Err(format!("it is an animation of the unit's mount ({made_for}), which can't be shown or given to it here yet"));
        }

        Err(format!("it was made for the skeleton {made_for}, and this unit's soldiers have {theirs}"))
    }

    /// The button that gives the clip that is played by itself to one of the unit's actions, the likeliest first.
    pub(super) fn use_for(&mut self, e: &mut Editor, id: &str) {
        // Three Kingdoms' animation tables are read alone.
        if e.game().key == "three_kingdoms" {
            return;
        }

        let Some(clip) = self.slot.strip_prefix(FILE).map(str::to_owned) else { return };
        if self.own_place(e).is_none() {
            return;
        }

        let mut filters = std::mem::take(&mut self.use_filters);
        let places = || {
            let all = self.clip_places(&clip).into_iter();
            all.map(|(id, name)| Item { key: id[ACTION.len()..].to_owned(), name }).collect::<Vec<_>>().into()
        };
        let action = item_picker_of(&mut filters, id, "Use for...", places, 110.0);
        self.use_filters = filters;
        if gui::is_item_hovered() {
            gui::set_tooltip("Have this unit play the animation, with its events, for one of its actions");
        }

        if let Some(action) = action {
            let said = self.give_clip(e, &clip, &action);
            e.status(said.as_ref().unwrap_or_else(|why| why), said.is_err());
        }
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

    /// Where the unit's own animations go. None: it can't have any (no row of the DB for its men, or tables that aren't Attila's).
    pub(super) fn own_place(&self, e: &Editor) -> Option<OwnPlace> {
        let (c, vfs) = (self.catalog.as_ref()?, e.vfs()?);
        let l = c.land_units.get(&self.unit)?;
        let table = c.tables.get(&l.man_animation)?;
        let there = table.fragments.iter().any(|f| vfs.owner(&fragment_path(f)).is_some());
        there.then(|| OwnPlace { land: l.land.clone(), table: l.man_animation.clone(), own: own_table(&l.land) })
    }

    /// If the project gives the unit animations of its own.
    pub(super) fn has_own_clips(&self) -> bool {
        let land = self.catalog.as_ref().and_then(|c| c.land_units.get(&self.unit));
        land.is_some_and(|l| l.man_animation == own_table(&l.land))
    }

    /// Has the unit play a clip for one of its actions, in the place of all the action has.
    pub(super) fn give_clip(&mut self, e: &mut Editor, clip: &str, action: &str) -> Result<String, String> {
        crate::require_editable(e.game().key)?;
        self.fits_unit(e, clip)?;
        let (Some(vfs), Some(c)) = (e.vfs().cloned(), self.catalog.clone()) else {
            return Err("the unit tables aren't read yet".to_owned());
        };
        let (land, _) = land_of(&c, &self.unit)?;
        let set = self.models.first().map(|m| &m.man.set).ok_or("the unit is still loading")?;
        let fragment = set.fragment_of(action).ok_or_else(|| format!("the unit has no action {action}"))?.to_owned();

        // The clip in the action's place, in a fragment of the unit's own.
        let read = |p: &str| vfs.read(p).ok();
        let bytes = read(&fragment_path(&fragment)).ok_or_else(|| format!("{} isn't there", fragment_path(&fragment)))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{fragment} is no plain text"))?;
        let mut beside = events::paths(clip);
        let own_events = beside.iter().any(|p| vfs.owner(p).is_some());
        if !own_events && e.loose_copy(clip).is_none() {
            // The clip is the game's: what is made for this unit isn't put beside it.
            beside = own_events::new_files(&vfs, &own_table(&land), clip);
        }

        let (mut note, mut made) = (String::new(), None);
        let new = with_clip(&text, action, |old| {
            let here = if own_events {
                note = ", with its own sounds and events".to_owned();
                [0, 1].map(|k| vfs.owner(&beside[k]).is_some())
            } else {
                let files = self.events_like(e, clip, [&old.filename, &old.metadata, &old.metadata_sound]).unwrap_or_default();
                let here = [0, 1].map(|k| files[k].is_some());
                if here != [false; 2] {
                    note = ", with the sounds and events of the old one".to_owned();
                    made = Some(files);
                }

                here
            };
            let name = |k: usize| if here[k] { beside[k].clone() } else { String::new() };
            [clip.to_owned(), name(0), name(1)]
        });
        let new = new.ok_or_else(|| format!("{fragment} has no clip for {action}"))?;
        if let Some(files) = made {
            let [meta, sounds] = beside.clone();
            e.keep_events(&[clip.to_owned(), meta, sounds], &files)?;
        }

        self.slot = action.to_owned();
        self.playing = true;
        note += &self.keep_fragments(e, &self.unit.clone(), vec![(fragment, new)])?;
        Ok(format!("{} plays {} for {} now{note}", self.unit, file_name(clip), label(action)))
    }

    /// Gives a unit a table of its own with these texts for its fragments. What is to be told of other units.
    fn keep_fragments(&mut self, e: &mut Editor, unit: &str, texts: Vec<(String, String)>) -> Result<String, String> {
        let (Some(vfs), Some(schema), Some(c)) = (e.vfs().cloned(), self.schema.clone(), self.catalog.clone()) else {
            return Err("the unit tables aren't read yet".to_owned());
        };
        let (land, others) = land_of(&c, unit)?;
        let own = own_table(&land);
        let table = &c.land_units[unit].man_animation;
        let mut table = c.tables.get(table).cloned().ok_or_else(|| format!("no animation table '{table}'"))?;
        let mine = format!("{own}_");
        let mut files = vec![];
        for (fragment, text) in texts {
            let copy = if fragment.starts_with(&mine) { fragment.clone() } else { format!("{mine}{fragment}") };
            table.fragments.iter_mut().filter(|f| **f == fragment).for_each(|f| f.clone_from(&copy));
            files.push((fragment_path(&copy), text));
        }

        table.name.clone_from(&own);
        files.push((table_path(&own), table_text(&table)));

        // The row last: until it is there, nothing uses the files.
        let loose = e.loose_dir();
        let mut rows = LooksTables::load(&vfs, &schema, &loose, &ANIMATION_TABLES)?;
        let units = rows.table_mut("land_units");
        let row = units.row(&[("key", &land)]).ok_or("the unit has no land_units row")?;
        units.set(&row, &[("man_animation", &own)])?;
        let mut changed = vec![];
        for (path, text) in files {
            write(&loose, &path, &text)?;
            changed.push(path);
        }

        changed.extend(rows.save(e.game().key, &loose)?);
        self.reload_tables(e, &changed);
        Ok(if others.is_empty() { String::new() } else { format!(". So do the units with the same men: {}", others.join(", ")) })
    }

    /// Has the lines of a unit's table that play a clip with the events `from` name `to`, in fragments of its own. When that leaves them
    /// as the game's, the unit has the game's again. What is to be told of other units.
    pub(super) fn rename_events(
        &mut self,
        e: &mut Editor,
        unit: &str,
        clip: &str,
        from: &[String; 2],
        to: &[String; 2],
    ) -> Result<String, String> {
        let (Some(vfs), Some(c)) = (e.vfs().cloned(), self.catalog.clone()) else {
            return Err("the unit tables aren't read yet".to_owned());
        };
        let (land, _) = land_of(&c, unit)?;
        let table = c.tables.get(&c.land_units[unit].man_animation).ok_or("the unit has no animation table")?;
        let read = |f: &str| vfs.read(&fragment_path(f)).ok().and_then(|b| String::from_utf8(b).ok());
        let from = from.clone().map(|f| file_path(&f));
        let mut texts: Vec<(String, String)> = vec![];
        for f in &table.fragments {
            if !texts.iter().any(|(there, _)| there == f)
                && let Some(new) = read(f).and_then(|text| with_events(&text, clip, to, |l| named(l) == from))
            {
                texts.push((f.clone(), new));
            }
        }

        if texts.is_empty() {
            return Err(format!("no action of {unit} plays {} with these events any more", file_name(clip)));
        }

        let mine = format!("{}_", own_table(&land));
        let lines = |text: &str| {
            let all = parse_fragment(text)?.entries;
            Some(all.into_iter().map(|l| (named(&l), l.slot, file_path(&l.filename), l.flags)).collect::<Vec<_>>())
        };
        let as_the_games = |f: &String| {
            let changed = texts.iter().find(|(name, _)| name == f).map(|(_, text)| text.clone());
            let Some(theirs) = f.strip_prefix(&mine) else { return changed.is_none() };
            let theirs = read(theirs).and_then(|t| lines(&t));
            theirs.is_some() && changed.or_else(|| read(f)).and_then(|t| lines(&t)) == theirs
        };
        if table.fragments.iter().all(as_the_games) {
            return self.drop_own_clips(e, unit).map(|_| String::new());
        }

        self.keep_fragments(e, unit, texts)
    }

    /// The files the game's own line names for the events of a clip one of the unit's actions plays by a line of its own.
    pub(super) fn games_events(&self, e: &Editor, own: &str, action: &str, clip: &str) -> Option<[String; 2]> {
        let mine = self.models.first()?.man.set.fragment_of(action)?;
        let text = e.vfs()?.read(&fragment_path(mine.strip_prefix(&format!("{own}_"))?)).ok()?;
        let lines = parse_fragment(&String::from_utf8_lossy(&text))?.entries;
        lines.iter().find(|l| l.slot == action && file_path(&l.filename) == clip).map(named)
    }

    /// The project's files of the unit's own events.
    pub(super) fn own_event_files(&self, e: &Editor) -> Vec<String> {
        let Some(place) = self.own_place(e) else { return vec![] };
        let folder = own_events::folder(&place.own);
        let files = std::fs::read_dir(e.loose_dir().join(&folder)).into_iter().flatten().flatten();
        let names = files.map(|f| f.file_name().to_string_lossy().to_lowercase()).filter(|n| events::which(n).is_some());
        names.map(|n| format!("{folder}/{n}")).collect()
    }

    /// Gives the previewed unit the game's animations back, and removes the events made for it alone.
    pub(super) fn put_back_games(&mut self, e: &mut Editor) -> Result<String, String> {
        let files = self.own_event_files(e);
        let said = self.drop_own_clips(e, &self.unit.clone())?;
        for path in &files {
            let file = e.loose_dir().join(path);
            std::fs::remove_file(&file).map_err(|why| format!("{}: {why}", file.display()))?;
        }

        if let Some(folder) = files.first().and_then(|f| f.rsplit_once('/')) {
            // Only when nothing else is in it.
            let _ = std::fs::remove_dir(e.loose_dir().join(folder.0));
        }

        e.loose_changed_all(&files);
        Ok(said)
    }

    /// The events of an animation (its files: the clip, its events, its sounds) made to fit a clip of this unit's soldiers.
    pub(super) fn events_like(&mut self, e: &Editor, clip: &str, old: [&str; 3]) -> Option<events::EventFiles> {
        let vfs = e.vfs()?.clone();
        let read = |p: &str| vfs.read(&file_path(p)).ok();
        let new = self.on_their_skeleton(e, clip)?;
        let sounds = self.timeline.sounds(e)?;
        let model = self.models.first()?;
        let files = [1, 2].map(|k| Some(old[k]).filter(|p| !p.is_empty()).and_then(read).map(Into::into));
        // Of a clip that can't be read the length isn't known: the times stay.
        let length = read(old[0]).and_then(|b| Animation::decode(&b, usize::MAX)).map_or_else(|| new.duration(), |a| a.duration());
        Some(events::encode(&events::fit(&events::decode(&files), length, &new, &model.man.rig.skeleton, &sounds.footsteps)))
    }

    /// A clip as the soldiers play it.
    pub(super) fn on_their_skeleton(&self, e: &Editor, clip: &str) -> Option<Animation> {
        let mut anim = Animation::decode(&e.vfs()?.read(clip).ok()?, usize::MAX)?;
        anim.on_skeleton(&self.models.first()?.man.rig.skeleton);
        Some(anim)
    }

    /// Has the project's own fragments name the files a clip's events are in: all lines of the clip, or those that name `from`.
    pub(super) fn name_events(
        &mut self,
        e: &mut Editor,
        clip: &str,
        files: &[String; 2],
        from: Option<&[String; 2]>,
    ) -> Result<(), String> {
        let loose = e.loose_dir();
        let mut changed = vec![];
        for file in std::fs::read_dir(loose.join(FRAGMENTS)).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().to_lowercase();
            if !name.starts_with(OWN) || !name.ends_with(".txt") {
                continue;
            }

            let path = format!("{FRAGMENTS}/{name}");
            let text = std::fs::read_to_string(file.path()).map_err(|why| format!("{path}: {why}"))?;
            if let Some(new) = with_events(&text, clip, files, |l| from.is_none_or(|f| named(l) == *f)) {
                write(&loose, &path, &new)?;
                changed.push(path);
            }
        }

        if !changed.is_empty() {
            self.reload_tables(e, &changed);
        }

        Ok(())
    }

    /// Gives a unit the game's animations back: the project's row and files for it go; the clips stay.
    fn drop_own_clips(&mut self, e: &mut Editor, unit: &str) -> Result<String, String> {
        crate::require_editable(e.game().key)?;
        let (Some(vfs), Some(schema), Some(c)) = (e.vfs().cloned(), self.schema.clone(), self.catalog.clone()) else {
            return Err("the unit tables aren't read yet".to_owned());
        };
        let (land, _) = land_of(&c, unit)?;
        let own = own_table(&land);
        if c.land_units[unit].man_animation != own {
            return Err("the unit has the game's animations".to_owned());
        }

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
        Ok(format!("{unit} has the game's animations again"))
    }

    /// Clips and what names them changed: the soldiers are made again.
    pub(super) fn forget_clips(&mut self, e: &Editor, paths: &[String]) {
        self.timeline.forget_files(paths);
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
}
