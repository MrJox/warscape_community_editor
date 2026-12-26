//! The import dialog: what is about to be imported, with what is unclear or wrong about each, and the few settings that matter. It opens
//! only when there is something to answer, or when the user asks for the settings of something imported.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::thread::JoinHandle;

use wce_formats::texture_convert::TextureRole;
use wce_game_lists::{BuildingLists, readable};
use wce_import::building::CATEGORIES;
use wce_import::clip::{Carry, ClipSettings};
use wce_import::look::Side;
use wce_import::part;
use wce_import::{Answer, Choices, Kind, Level, Project, Purpose, Refused};

use super::notice::{mark, marked_text, sentence};
use super::{DropAt, Row, plural};
use crate::editor::Editor;
use crate::{gui, icons, pickers, styled, theme};

const TITLE: &str = "Import";

/// The largest sizes of a texture; 0: as large as the source.
const SIZES: [u32; 6] = [0, 4096, 2048, 1024, 512, 256];

#[derive(Default)]
pub(super) struct Dialog {
    rows: Vec<Row>,
    refused: Vec<Refused>,
    selected: BTreeSet<usize>,

    /// Where Shift + click extends the selection from.
    anchor: usize,

    /// Where the files were dropped.
    at: Option<DropAt>,

    /// Lines being looked at again after a choice, by their place in `rows`.
    looking: Option<JoinHandle<Vec<(usize, Row)>>>,

    /// Lines to look at again once that is done.
    again: BTreeSet<usize>,
    filters: pickers::Filters,

    /// The game's folders with files of an ending.
    folders: BTreeMap<String, Vec<String>>,
    lists: Lists,

    /// A dropdown was open or a field being edited in the last frame: Esc was for that.
    busy: bool,
}

/// The game's lists for buildings, read on a thread the first time.
#[derive(Default)]
enum Lists {
    #[default]
    Unread,
    Reading(JoinHandle<BuildingLists>),
    Read(Arc<BuildingLists>),
}

/// What the user did with the dialog's lines.
enum Asked {
    /// A choice; `look`: the files have to be looked at again for it.
    Choose(Box<dyn Fn(&mut Choices)>, bool),
    LeaveOut,
    LookAgain,
}

fn choose(change: impl Fn(&mut Choices) + 'static) -> Option<Asked> {
    Some(Asked::Choose(Box::new(change), false))
}

fn choose_and_look(change: impl Fn(&mut Choices) + 'static) -> Option<Asked> {
    Some(Asked::Choose(Box::new(change), true))
}

pub(super) fn kind_icon(kind: Option<Kind>) -> &'static str {
    match kind {
        Some(Kind::Building) => icons::BUILDING_2,
        Some(Kind::Texture) => icons::IMAGE,
        Some(Kind::Ready) => icons::FILE,
        Some(Kind::Vegetation) => icons::TREE_PINE,
        Some(Kind::UnitPart | Kind::Skeleton | Kind::Clip) => icons::USER,
        Some(Kind::Ship) => icons::SAILBOAT,
        Some(_) => icons::BOX,
        None => icons::CIRCLE_HELP,
    }
}

pub(super) fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Texture => "Texture",
        Kind::Ready => "Game file",
        Kind::Building => "Building",
        Kind::SiegeVehicle => "Siege vehicle",
        Kind::Ship => "Ship",
        Kind::UnitPart => "Unit part",
        Kind::Prop => "Weapon, shield or prop",
        Kind::Clip => "Animation",
        Kind::Skeleton => "Skeleton",
        Kind::Vegetation => "Tree or plant",
        Kind::CampaignModel => "Campaign model",
        Kind::TileMesh => "Tile mesh",
    }
}

fn role_name(role: TextureRole) -> &'static str {
    match role {
        TextureRole::Colour => "Colour",
        TextureRole::Blended => "Colour that blends (glass, smoke)",
        TextureRole::ColourAndData => "Colour, with data in alpha",
        TextureRole::Specular => "Specular",
        TextureRole::Gloss => "Gloss",
        TextureRole::Mask => "Mask of faction colours",
        TextureRole::Normal => "Normal map",
        TextureRole::Parallax => "Parallax",
        TextureRole::Data => "Data (dirt, decal masks)",
        TextureRole::Density => "Density",
        TextureRole::Plain => "Colour without alpha",
    }
}

fn purpose_name(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Building => "Buildings",
        Purpose::Unit => "Units",
        Purpose::Ship => "Ships",
        Purpose::Decal => "Decals",
        Purpose::Campaign => "The campaign map",
    }
}

/// A dropdown of `options` (value, name): the one picked. `current` is lit; `shown` is what it says closed.
fn pick<T: Copy + PartialEq>(id: &str, tip: &str, width: f32, shown: &str, current: Option<T>, options: &[(T, &str)]) -> Option<T> {
    let mut picked = None;
    gui::set_next_item_width(width);
    let open = gui::begin_combo(&format!("##{id}"), shown);
    if !tip.is_empty() && gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }

    if open {
        for &(value, name) in options {
            if gui::selectable(name, current == Some(value), 0) {
                picked = Some(value);
            }
        }

        gui::end_combo();
    }

    picked
}

/// The one value all have, or None.
fn common<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

const SEVERAL: &str = "(several)";

impl Dialog {
    /// Its lines that would be imported.
    fn ready(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| !r.blocked())
    }

    fn add(&mut self, rows: Vec<Row>, refused: Vec<Refused>, at: Option<DropAt>) {
        for row in rows {
            // The same thing asked for twice is one line, the newer.
            let path = row.asset.settings_path();
            match self.rows.iter_mut().find(|r| r.asset.settings_path() == path) {
                Some(old) => *old = row,
                None => self.rows.push(row),
            }
        }

        self.refused.extend(refused);
        self.at = at.or(self.at.take());

        // What needs an answer first.
        let worst = |r: &Row| std::cmp::Reverse(r.problems().map(|p| p.level).max());
        self.rows.sort_by_key(worst);
        self.selected = BTreeSet::from([0]);
        self.anchor = 0;
    }

    fn apply(&mut self, project: &Project, asked: Asked) {
        let selected: Vec<usize> = self.selected.iter().copied().filter(|&i| i < self.rows.len()).collect();
        match asked {
            Asked::Choose(change, look) => {
                for &i in &selected {
                    let row = &mut self.rows[i];
                    change(&mut row.choices);
                    row.asset.choose(&row.choices);
                    row.tried.clear();
                }

                if look {
                    self.again.extend(selected);
                }
            }

            Asked::LookAgain => self.again.extend(selected),
            Asked::LeaveOut => {
                // The places of the lines after it change: what is being looked at is looked at again.
                self.looking = None;
                for &i in selected.iter().rev() {
                    self.rows.remove(i);
                }

                self.selected = selected.first().map(|&i| i.min(self.rows.len().saturating_sub(1))).into_iter().collect();

                // One of them may have been what kept another from being imported.
                self.again = (0..self.rows.len()).filter(|&i| self.rows[i].blocked()).collect();
            }
        }

        self.look(project);
    }

    /// Looks at lines again on a thread, and takes what came of the last time.
    fn look(&mut self, project: &Project) {
        if self.looking.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(rows) = self.looking.take().and_then(|j| j.join().ok())
        {
            for (i, row) in rows {
                // A choice made meanwhile is looked at next.
                if !self.again.contains(&i)
                    && let Some(old) = self.rows.get_mut(i)
                {
                    *old = row;
                }
            }
        }

        if self.looking.is_none() && !self.again.is_empty() {
            let rows: Vec<(usize, Row)> =
                std::mem::take(&mut self.again).into_iter().filter_map(|i| Some((i, self.rows.get(i)?.clone()))).collect();
            let project = project.clone();
            self.looking = Some(std::thread::spawn(move || rows.into_iter().map(|(i, r)| (i, r.look(&project))).collect()));
        }
    }

    fn building_lists(&mut self, files: Option<Arc<dyn wce_vfs::files::Files>>) -> Arc<BuildingLists> {
        self.lists = match (std::mem::take(&mut self.lists), files) {
            (Lists::Unread, Some(files)) => Lists::Reading(std::thread::spawn(move || BuildingLists::load(files.as_ref()))),
            (Lists::Reading(j), _) if j.is_finished() => Lists::Read(Arc::new(j.join().unwrap_or_default())),
            (other, _) => other,
        };
        if let Lists::Read(l) = &self.lists { l.clone() } else { Arc::default() }
    }

    /// The list of what is imported.
    fn draw_lines(&mut self) {
        let (ctrl, shift) = (gui::io().KeyCtrl, gui::io().KeyShift);
        for (i, row) in self.rows.iter().enumerate() {
            let at = gui::cursor_pos_x();
            let looked = self.again.contains(&i);
            let label = format!("{}  {}##line{i}", kind_icon(row.asset.kind), row.asset.name);
            if gui::selectable(&label, self.selected.contains(&i), 0) {
                if shift {
                    self.selected = (self.anchor.min(i)..=self.anchor.max(i)).collect();
                } else if !ctrl {
                    self.selected = BTreeSet::from([i]);
                    self.anchor = i;
                } else if !self.selected.remove(&i) {
                    self.selected.insert(i);
                    self.anchor = i;
                }
            }

            let worst = row.problems().max_by_key(|p| p.level);
            if gui::is_item_hovered() {
                let from: Vec<String> = row.asset.sources.iter().map(|s| s.from.display().to_string()).collect();
                let why = worst.map_or(String::new(), |p| format!("\n{}", p.text));
                gui::set_tooltip(&format!("{}{why}", from.join("\n")));
            }

            let (icon, colour) = match worst.map(|p| p.level) {
                _ if looked => (icons::REFRESH_CW, theme::dim()),
                Some(level) if level > Level::Note => mark(level),
                _ => (icons::CIRCLE_CHECK, theme::success()),
            };
            gui::same_line_at(at + gui::content_region_avail().x - gui::calc_text_width(icon));
            gui::text_colored(colour, icon);
        }

        if !self.refused.is_empty() {
            gui::spacing();
            gui::separator_text("Can't be imported");
            for r in &self.refused {
                let name = r.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                gui::text_disabled(&format!("{}  {name}", icons::CIRCLE_X));
                if gui::is_item_hovered() {
                    gui::set_tooltip(&format!("{}\n{}", r.path.display(), r.why));
                }
            }
        }
    }

    /// What is wrong with the lines selected, each with its answer where it is a click.
    fn draw_problems(&self, rows: &[&Row]) -> Option<Asked> {
        let mut asked = None;
        let mut shown: Vec<(&wce_import::Problem, usize)> = vec![];
        for p in rows.iter().flat_map(|r| r.problems()) {
            match shown.iter_mut().find(|(q, _)| *q == p) {
                Some((_, n)) => *n += 1,
                None => shown.push((p, 1)),
            }
        }

        shown.sort_by_key(|(p, _)| std::cmp::Reverse(p.level));
        for (k, (p, n)) in shown.iter().enumerate().take(12) {
            let times = if *n > 1 { format!(" ({n} of them)") } else { String::new() };
            marked_text(p.level, &format!("{}{times}", sentence(&p.text)));
            if p.level < Level::Question {
                continue;
            }

            match p.answer {
                Some(Answer::Overwrite) => {
                    if gui::button(&format!("Write over it##answer{k}")) {
                        asked = choose(|c| c.overwrite = true);
                    }
                }

                Some(Answer::Side) => {
                    if gui::button(&format!("Take the project's##answer{k}")) {
                        asked = choose_and_look(|c| c.side = Some(Side::Project));
                    }

                    gui::same_line();
                    if gui::button(&format!("Take the original##answer{k}")) {
                        asked = choose_and_look(|c| c.side = Some(Side::Original));
                    }
                }

                _ => {}
            }
        }

        if shown.len() > 12 {
            gui::text_disabled(&format!("and {} more", shown.len() - 12));
        }

        asked
    }

    /// The settings of the lines selected.
    fn draw_settings(&mut self, e: &mut Editor) -> Option<Asked> {
        let selected: Vec<usize> = self.selected.iter().copied().filter(|&i| i < self.rows.len()).collect();
        let rows: Vec<&Row> = selected.iter().map(|&i| &self.rows[i]).collect();
        let first = *rows.first()?;
        let mut asked = None;

        gui::text(&if rows.len() == 1 { first.asset.name.clone() } else { format!("{} selected", plural(rows.len(), "asset")) });
        let buttons = gui::button_width(icons::REFRESH_CW) + gui::button_width(icons::TRASH_2) + gui::item_spacing().x;
        gui::same_line_at(gui::cursor_pos_x() + gui::content_region_avail().x - buttons);
        if styled::icon_button(icons::REFRESH_CW, "look_again", "Look at the files again: they were put right meanwhile.") {
            asked = Some(Asked::LookAgain);
        }

        gui::same_line();
        if styled::icon_button(icons::TRASH_2, "leave_out", "Leave it out. Its files stay where they are.") {
            asked = Some(Asked::LeaveOut);
        }

        gui::separator();
        asked = self.draw_problems(&rows).or(asked);
        gui::spacing();

        let kind = common(rows.iter().map(|r| r.asset.kind));
        let scenes = rows.iter().all(|r| r.asset.name.to_ascii_lowercase().ends_with(".cs2"));

        // What can't be read needs another file, not an answer.
        let asked_for = rows.iter().any(|r| r.problems().any(|p| p.answer == Some(Answer::Kind)));
        if asked_for || (scenes && kind != Some(None)) {
            let r = styled::row("What it is", "What the game gets from the file.");
            let shown = match kind {
                Some(Some(k)) => kind_name(k),
                Some(None) => "Choose...",
                None => SEVERAL,
            };
            gui::set_next_item_width(r.width);
            if gui::begin_combo("##kind", shown) {
                for k in [Kind::Building, Kind::UnitPart, Kind::Prop, Kind::Clip, Kind::Skeleton] {
                    if gui::selectable(kind_name(k), kind == Some(Some(k)), 0) {
                        asked = choose_and_look(move |c| c.kind = Some(k));
                    }
                }

                gui::begin_disabled(true);
                for k in [Kind::Vegetation, Kind::Ship, Kind::CampaignModel] {
                    gui::selectable(&format!("{} (not yet)", kind_name(k)), kind == Some(Some(k)), 0);
                }

                gui::end_disabled();
                gui::end_combo();
            }
        }

        let settings = match kind.flatten() {
            Some(Kind::Building) => {
                let lists = e.files();
                drop(rows);
                let lists = self.building_lists(lists);
                self.draw_building(&selected, &lists)
            }

            Some(Kind::Texture) => self.draw_texture(&selected, e),
            Some(Kind::UnitPart | Kind::Prop) => {
                drop(rows);
                self.draw_part(&selected, e)
            }

            Some(Kind::Clip) => {
                drop(rows);
                self.draw_clip(&selected, e)
            }

            Some(Kind::Ready) => self.draw_ready(&selected, e),
            _ => None,
        };
        settings.or(asked)
    }

    fn draw_building(&mut self, selected: &[usize], lists: &BuildingLists) -> Option<Asked> {
        let all: Vec<_> = selected.iter().filter_map(|&i| self.rows[i].asset.building.clone()).collect();
        let first = all.first()?;
        let mut asked = None;

        let r = styled::row("Category", "What the game takes it for: a gate opens, a fort wall is climbed and breached, a tower shoots.");
        let category = common(all.iter().map(|b| b.category.as_str()));
        let names: Vec<(&'static str, String)> = CATEGORIES.iter().map(|&c| (c, readable(c))).collect();
        let options: Vec<(&'static str, &str)> = names.iter().map(|(c, n)| (*c, n.as_str())).collect();
        let shown = category.map_or_else(|| SEVERAL.to_owned(), readable);
        let current = CATEGORIES.iter().copied().find(|c| category == Some(*c));
        if let Some(c) = pick("category", "", r.width, &shown, current, &options) {
            asked = choose(move |x| x.building.category = Some(c.to_owned()));
        }

        let r = styled::row("Made of", "The material of its sounds, when it is hit and when it breaks.");
        gui::set_next_item_width(r.width);
        let sound = common(all.iter().map(|b| b.sound.as_str())).unwrap_or(SEVERAL);
        let own = [sound.to_owned()];
        let sounds: &[String] = if lists.sounds.is_empty() { &own } else { &lists.sounds };
        if let Some(s) = pickers::search_combo("##sound", "", self.filters.get_mut("sound"), sound, sounds) {
            asked = choose(move |x| x.building.sound = Some(s.clone()));
        }

        let r = styled::row("Hit points", "How much it takes before it falls. The game's houses have 500, its stone walls thousands.");
        gui::set_next_item_width(r.width);
        let mut hit_points = first.hit_points;
        if gui::drag_int_range("##hit_points", &mut hit_points, 5.0, 1, 1_000_000, "%d") {
            asked = choose(move |x| x.building.hit_points = Some(hit_points));
        }

        if !gui::collapsing_header("Advanced", 0) {
            return asked;
        }

        let toggle = |id: &str, label: &str, on: bool, tip: &str| {
            let mut on = on;
            let (_, clicked) = styled::toggle_row(id, label, &mut on, tip);
            gui::new_line();
            clicked.then_some(on)
        };
        if let Some(on) = toggle("can_burn", "Burns", first.can_burn, "Fire arrows and torches set it on fire.") {
            asked = choose(move |x| x.building.can_burn = Some(on));
        }

        let r = styled::row("Fires apart", "The distance between the fires on it, in metres.");
        gui::set_next_item_width(r.width);
        let mut spacing = first.fire_spacing;
        if gui::drag_float("##fire_spacing", &mut spacing, 0.1, 0.5, 200.0, "%.1f m") {
            asked = choose(move |x| x.building.fire_spacing = Some(spacing));
        }

        let tip = "Arrows and stones hit its shape (its collision3d mesh). Off: only its outline on the ground.";
        if let Some(on) = toggle("collision_3d", "Hit by its shape", first.collision_3d, tip) {
            asked = choose(move |x| x.building.collision_3d = Some(on));
        }

        if let Some(on) = toggle("joiner", "Joins walls", first.joiner, "A piece between two walls, as a tower at a corner.") {
            asked = choose(move |x| x.building.joiner = Some(on));
        }

        let tip = "Not one of a settlement's own buildings: scenery that isn't counted when the settlement is taken.";
        if let Some(on) = toggle("auxiliary", "Auxiliary", first.auxiliary, tip) {
            asked = choose(move |x| x.building.auxiliary = Some(on));
        }

        let r = styled::row("Shoots with", "What a tower shoots with.");
        gui::set_next_item_width(r.width);
        const NOTHING: &str = "nothing";
        let gun = common(all.iter().map(|b| b.gun_type.as_deref().unwrap_or(NOTHING))).unwrap_or(SEVERAL);
        let guns: Vec<&str> = std::iter::once(NOTHING).chain(lists.guns.iter().map(String::as_str)).collect();
        if let Some(g) = pickers::search_combo("##gun", "", self.filters.get_mut("gun"), gun, &guns) {
            let g = if g == NOTHING { String::new() } else { g };
            asked = choose(move |x| x.building.gun_type = Some(g.clone()));
        }

        let r = styled::row("Collapse speed", "The frames a second of its collapse, as it was animated.");
        gui::set_next_item_width(r.width);
        let mut fps = first.fps;
        if gui::drag_float("##fps", &mut fps, 0.1, 1.0, 120.0, "%.0f fps") {
            asked = choose(move |x| x.building.fps = Some(fps));
        }

        asked
    }

    /// The settings of unit parts, weapons and props.
    fn draw_part(&mut self, selected: &[usize], e: &mut Editor) -> Option<Asked> {
        let folders = self.folders.entry(part::FOLDER.to_owned()).or_insert_with(|| {
            let files = e.vfs().map(|v| v.list(part::FOLDER, ".rigid_model_v2")).unwrap_or_default();
            let below = |f: &&str| Some(f.strip_prefix(part::FOLDER)?.trim_start_matches('/').rsplit_once('/')?.0.to_owned());
            files.iter().filter_map(below).collect::<BTreeSet<String>>().into_iter().collect()
        });
        let target = common(selected.iter().map(|&i| self.rows[i].asset.target.as_str()));
        let below = |t: &str| t.strip_prefix(part::FOLDER).map_or(t, |t| t.trim_start_matches('/')).to_owned();
        let shown = match target {
            Some("") => "Choose...".to_owned(),
            Some(t) => below(t),
            None => SEVERAL.to_owned(),
        };
        let mut asked = None;
        let r = styled::row("Part of", "The game's folder with others like it. Type a new one's name to use it.");
        gui::set_next_item_width(r.width);
        let filter = self.filters.get_mut("part");
        let typed = wce_import::names::folder(filter.trim());
        let new = !typed.is_empty() && !folders.contains(&typed);
        let with_new: Vec<&str> = folders.iter().map(String::as_str).chain(new.then_some(typed.as_str())).collect();
        if let Some(picked) = pickers::search_combo("##part", target.unwrap_or_default(), filter, &shown, &with_new) {
            asked = choose_and_look(move |x| x.target = Some(format!("{}/{picked}", part::FOLDER)));
        }

        if selected.iter().any(|&i| self.rows[i].asset.kind != Some(Kind::UnitPart)) {
            return asked;
        }

        let tip = "Whose animations move it. The ones that have all of its bones come first; rome_man_game is the men of battles.";
        self.draw_skeleton(selected, tip, e).or(asked)
    }

    /// The row with a part's or an animation's skeleton.
    fn draw_skeleton(&mut self, selected: &[usize], tip: &str, e: &mut Editor) -> Option<Asked> {
        // Those that fit the first, then the others: what they lack is said once one is chosen.
        let of = |a: &wce_import::Asset| a.part.as_ref().map(|p| p.skeleton.clone()).or_else(|| Some(a.clip.as_ref()?.skeleton.clone()));
        let all: Vec<String> = selected.iter().filter_map(|&i| of(&self.rows[i].asset)).collect();
        let current = common(all.iter().map(String::as_str));
        let shown = match current {
            Some("") => "Choose...",
            Some(s) => s,
            None => SEVERAL,
        };
        let mut names = selected.first().map(|&i| self.rows[i].asset.fits.clone()).unwrap_or_default();
        let project = e.importer();
        let others: Vec<String> = project.skeletons().all().iter().map(|s| s.name.clone()).filter(|n| !names.contains(n)).collect();
        names.extend(others);
        let r = styled::row("Skeleton", tip);
        gui::set_next_item_width(r.width);
        let picked = pickers::search_combo("##skeleton", "", self.filters.get_mut("skeleton"), shown, &names)?;
        choose_and_look(move |x| x.part.skeleton = Some(picked.clone()))
    }

    /// The settings of animations.
    fn draw_clip(&mut self, selected: &[usize], e: &mut Editor) -> Option<Asked> {
        let tip = "The one it was animated on. The ones whose bones it has come first; rome_man_game is the men of battles.";
        let mut asked = self.draw_skeleton(selected, tip, e);
        let all: Vec<_> = selected.iter().filter_map(|&i| self.rows[i].asset.clip.clone()).collect();
        let first = all.first()?.clone();
        if !gui::collapsing_header("Advanced", 0) {
            return asked;
        }

        let r =
            styled::row("Frames a second", "How finely it is stored; the game's own have 20. It plays at the speed it was animated at.");
        gui::set_next_item_width(r.width);
        let mut fps = first.fps;
        if gui::drag_float("##clip_fps", &mut fps, 0.1, 1.0, 120.0, "%.0f fps") {
            asked = choose(move |x| x.clip.fps = Some(fps));
        }

        let name = |c: Carry| match c {
            Carry::Still => "Left to the game",
            Carry::Turn => "Turns",
            Carry::Move => "Turns and moves",
        };
        type Put = fn(&mut wce_import::look::ClipChoices, Carry);
        let rows: [(&str, &str, &str, fn(&ClipSettings) -> Carry, Put); 3] = [
            (
                "body",
                "Body",
                "Moving bones too is for clips that stretch or shift them, as some of creatures.",
                |c| c.body,
                |x, c| x.body = Some(c),
            ),
            ("face", "Face", "Battle clips leave the face alone.", |c| c.face, |x, c| x.face = Some(c)),
            (
                "hands",
                "Hands",
                "Battle clips leave the fingers to the hand poses of the unit's animations.",
                |c| c.hands,
                |x, c| x.hands = Some(c),
            ),
        ];
        for (id, label, tip, get, put) in rows {
            let r = styled::row(label, tip);
            let current = common(all.iter().map(get));
            let options: Vec<(Carry, &str)> = Carry::ALL.into_iter().skip(usize::from(id == "body")).map(|c| (c, name(c))).collect();
            if let Some(picked) = pick(id, "", r.width, current.map_or(SEVERAL, name), current, &options) {
                asked = choose(move |x| put(&mut x.clip, picked));
            }
        }

        self.draw_folder(selected, "anim", e).or(asked)
    }

    /// The row that says what textures are used by, which is where they go.
    fn draw_purpose(&self, selected: &[usize]) -> Option<Asked> {
        let target = common(selected.iter().map(|&i| self.rows[i].asset.target.as_str()));
        let current = Purpose::ALL.into_iter().find(|p| target == Some(p.textures()));
        let r = styled::row("Used by", "Which models look for it: that is the folder of the game it goes in.");
        let options = Purpose::ALL.map(|p| (p, purpose_name(p)));
        let shown = match (current, target) {
            (Some(p), _) => purpose_name(p),
            (None, Some("")) => "Choose...",
            (None, Some(folder)) => folder,
            (None, None) => SEVERAL,
        };
        let picked = pick("purpose", target.unwrap_or_default(), r.width, shown, current, &options)?;
        choose_and_look(move |x| (x.purpose, x.target) = (Some(picked), None))
    }

    /// The row with the game's folder, for the files of an ending.
    fn draw_folder(&mut self, selected: &[usize], ending: &str, e: &Editor) -> Option<Asked> {
        let folders = self.folders.entry(ending.to_owned()).or_insert_with(|| {
            let files = e.vfs().map(|v| v.list("", &format!(".{ending}"))).unwrap_or_default();
            let folders: BTreeSet<String> = files.iter().filter_map(|f| f.rsplit_once('/').map(|(folder, _)| folder.to_owned())).collect();
            folders.into_iter().collect()
        });
        let target = common(selected.iter().map(|&i| self.rows[i].asset.target.as_str()));
        let r = styled::row("Game folder", "The folder the game finds it in. Type a new one's name to use it.");
        gui::set_next_item_width(r.width);
        let filter = self.filters.get_mut("folder");
        let typed = wce_import::names::folder(filter.trim());
        let shown = match target {
            Some("") => "Choose...",
            Some(t) => t,
            None => SEVERAL,
        };
        let new = typed.contains('/') && !folders.contains(&typed);
        let with_new: Vec<&str> = new.then_some(typed.as_str()).into_iter().chain(folders.iter().map(String::as_str)).collect();
        let picked = pickers::search_combo("##folder", target.unwrap_or_default(), filter, shown, &with_new)?;
        choose_and_look(move |x| x.target = Some(picked.clone()))
    }

    fn draw_texture(&mut self, selected: &[usize], e: &Editor) -> Option<Asked> {
        let all: Vec<_> = selected.iter().filter_map(|&i| self.rows[i].asset.texture).collect();
        let first = *all.first()?;
        let mut asked = None;
        let role = common(all.iter().map(|t| t.role));

        // What several files make, or a name ends with, can't be another thing.
        let by_name = all.iter().any(|t| !t.role.parts().is_empty());
        let r = styled::row(
            "What it shows",
            "It says how the texture is compressed. The end of its name tells: _diffuse, _normal, _specular...",
        );
        let asked_for = selected.iter().any(|&i| self.rows[i].problems().any(|p| p.answer == Some(Answer::Role) && p.blocks()));
        let shown = if asked_for { "Choose..." } else { role.map_or(SEVERAL, role_name) };
        if by_name {
            gui::align_text_to_frame_padding();
            gui::text(shown);
        } else {
            let options: Vec<(TextureRole, &str)> =
                TextureRole::ALL.into_iter().filter(|r| r.parts().is_empty()).map(|r| (r, role_name(r))).collect();
            if let Some(picked) = pick("role", "", r.width, shown, role.filter(|_| !asked_for), &options) {
                asked = choose_and_look(move |x| x.role = Some(picked));
            }
        }

        asked = self.draw_purpose(selected).or(asked);
        if gui::collapsing_header("Advanced", 0) {
            let r = styled::row("Largest size", "A larger source is made smaller. Memory is what the game runs out of first.");
            let name = |s: u32| if s == 0 { "As large as the source".to_owned() } else { format!("{s} pixels") };
            let names = SIZES.map(|s| (s, name(s)));
            let options: Vec<(u32, &str)> = names.iter().map(|(s, n)| (*s, n.as_str())).collect();
            let size = common(all.iter().map(|t| t.options.max_size.unwrap_or(0)));
            let shown = size.map_or_else(|| SEVERAL.to_owned(), name);
            let current = size.or(first.options.max_size);
            if let Some(size) = pick("max_size", "", r.width, &shown, current, &options) {
                asked = choose(move |x| x.max_size = Some(size));
            }

            asked = self.draw_folder(selected, "dds", e).or(asked);
        }

        asked
    }

    fn draw_ready(&mut self, selected: &[usize], e: &Editor) -> Option<Asked> {
        let ending = |i: &usize| wce_import::names::split(&self.rows[*i].asset.name).1;
        let ending = common(selected.iter().map(ending))?;
        let purpose = if ending == "dds" { self.draw_purpose(selected) } else { None };
        self.draw_folder(selected, &ending, e).or(purpose)
    }
}

impl Editor {
    /// Opens the dialog with these lines, or adds them to it.
    pub(super) fn open_import_dialog(&mut self, rows: Vec<Row>, refused: Vec<Refused>, at: Option<DropAt>) {
        self.imports.dialog.get_or_insert_default().add(rows, refused, at);
    }

    /// It looks at files on a thread.
    pub(super) fn import_dialog_busy(&self) -> bool {
        self.imports.dialog.as_ref().is_some_and(|d| d.looking.is_some() || !d.again.is_empty())
    }

    /// The Import button: what can be imported is, what can't stays in the dialog.
    pub(super) fn press_import(&mut self) -> Result<(), String> {
        let mut d = self.imports.dialog.take().ok_or("the dialog is not open")?;
        if d.looking.is_some() || !d.again.is_empty() {
            self.imports.dialog = Some(d);
            return Err("it still looks at the files".to_owned());
        }

        let (stay, go): (Vec<Row>, Vec<Row>) = std::mem::take(&mut d.rows).into_iter().partition(Row::blocked);
        if go.is_empty() {
            d.rows = stay;
            self.imports.dialog = Some(d);
            return Err("nothing in the dialog can be imported yet".to_owned());
        }

        self.import_rows(go, d.at.clone());
        if !stay.is_empty() {
            d.rows = stay;
            d.selected = BTreeSet::from([0]);
            self.imports.dialog = Some(d);
        }

        Ok(())
    }

    /// Script: selects a line, or all.
    pub(super) fn select_in_dialog(&mut self, name: &str) -> Result<String, String> {
        let d = self.imports.dialog.as_mut().ok_or("the dialog is not open")?;
        let found: BTreeSet<usize> = (0..d.rows.len()).filter(|&i| name == "all" || d.rows[i].asset.name == name).collect();
        if found.is_empty() {
            return Err(format!("no line '{name}'"));
        }

        d.selected = found;
        Ok(String::new())
    }

    /// Script: choices for the lines selected.
    pub(super) fn set_in_dialog(&mut self, words: &[String]) -> Result<(), String> {
        let project = self.importer();
        let d = self.imports.dialog.as_mut().ok_or("the dialog is not open")?;
        for w in words {
            if !Choices::default().take(w)? {
                return Err(format!("'{w}' is no choice"));
            }

            let w = w.clone();
            let look = ["for=", "to=", "kind=", "role=", "from=", "skeleton="].iter().any(|k| w.starts_with(k));
            let change = move |c: &mut Choices| drop(c.take(&w));
            d.apply(&project, Asked::Choose(Box::new(change), look));
        }

        Ok(())
    }

    /// Script: what the dialog shows.
    pub(super) fn describe_import_dialog(&self) -> Result<String, String> {
        let d = self.imports.dialog.as_ref().ok_or("the dialog is not open")?;
        let mut out = vec![];
        for r in &d.rows {
            out.push(format!("{} -> {}", r.asset.name, r.asset.target));
            out.extend(r.problems().map(|p| format!("  {p}")));
        }

        out.extend(d.refused.iter().map(|r| format!("{}: {}", r.path.display(), r.why)));
        Ok(out.join("\n"))
    }

    pub(super) fn draw_import_dialog(&mut self) {
        let Some(mut d) = self.imports.dialog.take() else { return };
        let project = self.importer();
        d.look(&project);

        // Another dialog may be open: this one waits for its end.
        if !gui::is_popup_open(TITLE) && !gui::is_any_popup_open() {
            gui::open_popup(TITLE);
        }

        let vp = gui::main_viewport();
        let centre = gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5);
        gui::set_next_window_pos(centre, gui::COND_APPEARING, gui::v2(0.5, 0.5));
        gui::set_next_window_size(gui::v2(820.0, 500.0), gui::COND_APPEARING);
        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_NO_SAVED_SETTINGS) {
            self.imports.dialog = Some(d);
            return;
        }

        let footer = gui::frame_height_with_spacing() + gui::item_spacing().y;
        let height = gui::content_region_avail().y - footer;
        if gui::begin_child("##lines", gui::v2(300.0, height), gui::CHILD_BORDERS, 0) {
            d.draw_lines();
        }

        gui::end_child();
        gui::same_line();
        if gui::begin_child("##settings", gui::v2(0.0, height), gui::CHILD_BORDERS, 0)
            && let Some(asked) = d.draw_settings(self)
        {
            d.apply(&project, asked);
        }

        gui::end_child();

        let (ready, all) = (d.ready().count(), d.rows.len());
        let looking = d.looking.is_some() || !d.again.is_empty();
        let label =
            if ready == all { format!("{}  Import", icons::DOWNLOAD) } else { format!("{}  Import {ready} of {all}", icons::DOWNLOAD) };
        let width = gui::button_width(&label).max(120.0);
        let cancel = gui::button_width("Cancel");
        gui::align_text_to_frame_padding();
        if looking {
            gui::text_disabled("Looking at the files...");
        } else if ready < all {
            gui::text_disabled(&format!("{} an answer or another file first.", if all - ready == 1 { "One needs" } else { "Some need" }));
        } else {
            gui::text_disabled(&plural(all, "asset"));
        }

        gui::same_line_at(gui::cursor_pos_x() + gui::content_region_avail().x - width - cancel - gui::item_spacing().x);
        let tip = if ready < all { "Imports the ones that are ready. The others stay here." } else { "" };
        let import = styled::primary_button(&label, width, ready > 0 && !looking, tip);
        gui::same_line();

        let escape = gui::is_key_pressed(gui::KEY_ESCAPE, false) && !d.busy;
        d.busy = gui::is_popup_over_open() || gui::is_any_item_active();
        let cancel = gui::button("Cancel") || escape;
        let empty = d.rows.is_empty() && d.refused.is_empty();
        if cancel || empty {
            gui::close_current_popup();
        } else {
            self.imports.dialog = Some(d);
            if import && self.press_import().is_ok() && self.imports.dialog.is_none() {
                gui::close_current_popup();
            }
        }

        gui::end_popup();
    }
}
