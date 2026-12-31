//! What only the characters of Thrones of Britannia start with, in the Inspector and for scripts: experience, skills, the province a
//! governor has and the estates (`wce_terrain::campaign_lords`). Their rows are on a character's page, and the estates of a settlement's
//! buildings on its own. Nothing of it is shown where the game's starts have none.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Filters, Item};
use wce_editor::{gui, icons, styled, theme};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::{GENERAL, TableCharacter};
use wce_terrain::campaign_lords::{Estate, MAX_SKILLS};
use wce_terrain::campaign_settlements::TableSettlement;
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::estates::Estates;
use wce_terrain_io::attila::lands::Lands;

use crate::armies::{Armies, Cell, Lists, Shown};
use crate::armies_ui::picker;
use crate::factions_ui::person;
use crate::settlements::{Settlements, Table};

type Finding = (bool, String, Option<Cell>);

/// An edit asked for in a character's page, done once it is drawn.
pub enum LordAct {
    Experience(u32),
    Skill(String, u32),
    NoSkill(String),

    /// Empty: of none.
    Govern(String),
    Hold(Estate),
    GiveBack(Estate),

    /// To the page of a settlement: its region.
    Show(String),
}

/// The land the characters' provinces and estates are in.
#[derive(Clone)]
pub struct Land {
    table: Arc<Table>,
    pub lands: Arc<Lands>,
    pub estates: Arc<Estates>,
}

impl Land {
    fn of<'a>(&'a self, faction: &'a str) -> impl Iterator<Item = &'a TableSettlement> {
        self.table.all.iter().filter(move |s| s.owner == faction)
    }

    /// The provinces a faction has land in, by name.
    pub fn provinces(&self, faction: &str) -> Vec<Item> {
        let mut keys: Vec<&str> = self.of(faction).filter_map(|s| self.lands.province_of(&s.region)).collect();
        keys.sort_unstable();
        keys.dedup();
        let mut items: Vec<Item> =
            keys.into_iter().map(|k| Item { key: k.to_owned(), name: format!("{}  {k}", self.lands.province(k)) }).collect();
        items.sort_by(|a, b| a.name.cmp(&b.name));
        items
    }

    /// The estates of a faction's settlements.
    pub fn estates(&self, faction: &str) -> Vec<Estate> {
        self.of(faction).flat_map(|s| self.estates.estates_of(s)).collect()
    }

    /// The estates the buildings of a region give.
    pub fn estates_in(&self, region: &str) -> Vec<Estate> {
        self.table.of(region).map(|s| self.estates.estates_of(s)).unwrap_or_default()
    }

    fn estate_label(&self, e: &Estate) -> String {
        let number = if e.number > 1 { format!(" {}", e.number) } else { String::new() };
        format!("{}{number}, {}", self.estates.estate_name(&e.kind), self.lands.region(&e.region))
    }
}

/// A character who can hold an estate or govern: a living man, a general.
fn is_lord(c: &TableCharacter) -> bool {
    c.alive && c.male && c.kind == GENERAL
}

fn tables(e: &Editor, doc: DocumentId) -> Option<&CampaignTables> {
    e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables)
}

/// Gives an estate to a character (empty: back to the leader of its region's owner). What was done.
pub fn give_estate(e: &mut Editor, doc: DocumentId, land: &Land, estate: &Estate, to: &str) -> Result<String, String> {
    let s = land.table.of(&estate.region).ok_or_else(|| format!("no settlement {} in the start", estate.region))?;
    if !land.estates.estates_of(s).contains(estate) {
        return Err(format!("the buildings of {} give no such estate", land.lands.region(&estate.region)));
    }
    let label = land.estate_label(estate);
    Armies::edit(e, doc, "an estate", |t| t.give_estate(estate, Some(to).filter(|t| !t.is_empty())))?;
    Ok(if to.is_empty() { format!("{label}: its owner's leader's") } else { format!("{label}: given") })
}

impl Settlements {
    /// The land as the tables have it; none until the game's lists of it are read.
    pub fn land(&mut self, e: &Editor, doc: DocumentId) -> Option<Land> {
        self.poll_estates(e, false);
        if self.loading() {
            return None;
        }
        Some(Land { table: self.table(e, doc)?, lands: self.lands(e, doc), estates: self.estates.clone() })
    }

    /// The rows of the estates a settlement's buildings give: who holds each. The one given, and to whom (empty: its owner's leader).
    pub(crate) fn estate_rows(
        filters: &mut Filters,
        e: &Editor,
        doc: DocumentId,
        land: &Land,
        shown: &Shown,
        lists: &Lists,
        s: &TableSettlement,
    ) -> Option<(Estate, String)> {
        let of = land.estates.estates_of(s);
        let held = tables(e, doc)?.held_estates();
        if of.is_empty() || s.owner.is_empty() {
            return None;
        }
        let label = |c: &TableCharacter| person(&lists.roster.full_name(&c.names), c);
        let theirs = || shown.characters.iter().filter(|c| c.faction == s.owner && is_lord(c));
        let leader = match theirs().find(|c| c.leader) {
            Some(c) => label(c),
            None => "Its owner's leader".to_owned(),
        };

        gui::separator_text("Estates");
        let mut given = None;
        for estate in of {
            let number = if estate.number > 1 { format!(" {}", estate.number) } else { String::new() };
            let name = format!("{}{number}", land.estates.estate_name(&estate.kind));
            let tip = format!("Who holds the estate ({name}): a man of its owner's faction, its leader unless given to another");
            let row = styled::inspector_row(&name, &tip);
            let holder = held.iter().find(|(h, _)| *h == estate).map(|(_, id)| id.as_str());
            let now = holder.map_or_else(|| leader.clone(), |id| shown.character(id).map_or(format!("? ({id})"), label));
            let items = || {
                let first = Item { key: String::new(), name: leader.clone() };
                let others = theirs().filter(|c| !c.leader).map(|c| Item { key: c.id.clone(), name: format!("{}  {}", label(c), c.id) });
                std::iter::once(first).chain(others).collect()
            };
            if let Some(to) = picker(filters, &format!("estate_{}_{}", estate.kind, estate.number), &now, items, row.width)
                && to != holder.unwrap_or_default()
            {
                given = Some((estate, to));
            }
        }
        given
    }

    /// What is wrong with who governs and who holds the estates.
    pub(crate) fn check_lords(&mut self, e: &Editor, doc: DocumentId, shown: &Shown, lists: &Lists) -> Vec<Finding> {
        if !shown.lords {
            return vec![];
        }
        let (Some(land), Some(t)) = (self.land(e, doc), tables(e, doc)) else { return vec![] };
        let mut out = vec![];
        let name = |c: &TableCharacter| lists.roster.full_name(&c.names);
        for (id, province) in t.governors() {
            let called = land.lands.province(&province);
            let Some(c) = shown.character(&id) else {
                out.push((true, format!("{called} is governed by a character who is not in the start ({id})"), None));
                continue;
            };
            if !land.provinces(&c.faction).iter().any(|p| p.key == province) {
                out.push((false, format!("{} governs {called}, where its faction has no settlement", name(c)), None));
            }
            if c.force.is_some() {
                out.push((false, format!("{} governs {called} and leads a force: the game's governors lead none", name(c)), None));
            }
        }
        for (estate, id) in t.held_estates() {
            let label = land.estate_label(&estate);
            let s = land.table.of(&estate.region);
            if !s.is_some_and(|s| land.estates.estates_of(s).contains(&estate)) {
                out.push((false, format!("{label}: no building there gives it, and the start leaves it out"), None));
            } else if shown.character(&id).map(|c| &c.faction) != s.map(|s| &s.owner) {
                out.push((false, format!("{label}: who holds it is not of the region's owner"), None));
            }
        }
        out
    }
}

impl Armies {
    /// Does what the page asked. What to say of it.
    pub fn do_lord(&mut self, e: &mut Editor, doc: DocumentId, land: Option<&Land>, id: &str, act: LordAct) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        let name = self.name(&c);
        let read = || land.ok_or_else(|| "the game's lists are still being read".to_owned());
        match act {
            LordAct::Experience(v) => Self::edit(e, doc, "a character's experience", |t| t.set_experience(id, v)).map(|()| String::new()),
            LordAct::Skill(key, level) => {
                let lists = self.lists.clone();
                let of = lists.lore.skills_of(&c.kind, shown.faction(&c), c.male);
                let skill = of.iter().find(|s| s.key == key).ok_or_else(|| format!("{name} can't have the skill {key}"))?;
                if level == 0 || level > skill.levels {
                    return Err(format!("{} has {} levels", skill.name, skill.levels));
                }
                // A character has one background.
                let has = tables(e, doc).map(|t| t.skills(id)).unwrap_or_default();
                let background = |k: &String| skill.background && lists.lore.skill(k).is_some_and(|s| s.background);
                let others: Vec<String> = has.into_iter().map(|(k, _)| k).filter(background).collect();
                Self::edit(e, doc, &format!("the skill {}", skill.name), |t| t.give_skill(id, &key, level, &others))?;
                Ok(format!("{name} has {} (level {level})", skill.name))
            }
            LordAct::NoSkill(key) => Self::edit(e, doc, "a character's skill", |t| {
                t.drop_skill(id, &key);
                Ok(String::new())
            }),
            LordAct::Govern(province) => {
                let land = read()?;
                if !province.is_empty() && !land.provinces(&c.faction).iter().any(|p| p.key == province) {
                    return Err(format!("its faction has no settlement in {}", land.lands.province(&province)));
                }
                Self::edit(e, doc, "a governor", |t| t.set_governor(id, &province))?;
                Ok(match province.is_empty() {
                    true => format!("{name} governs no province"),
                    false => format!("{name} governs {}", land.lands.province(&province)),
                })
            }
            LordAct::Hold(estate) => give_estate(e, doc, read()?, &estate, id),
            LordAct::GiveBack(estate) => {
                // One no building gives any more goes too.
                Self::edit(e, doc, "an estate", |t| t.give_estate(&estate, None))?;
                Ok(String::new())
            }
            LordAct::Show(_) => Ok(String::new()),
        }
    }

    /// The Inspector's rows of a living character's experience, skills, province and estates.
    pub(crate) fn lord_rows(
        &mut self,
        e: &Editor,
        doc: DocumentId,
        land: Option<&Land>,
        shown: &Shown,
        c: &TableCharacter,
        acts: &mut Vec<LordAct>,
    ) {
        let Some(t) = tables(e, doc).filter(|_| shown.lords && c.alive) else { return };
        let lists = self.lists.clone();
        let ranks = lists.lore.ranks(&t.campaign, &c.kind);
        self.experience_row(&ranks, c, t.experience(&c.id), acts);
        self.skill_rows(shown, c, &t.skills(&c.id), acts);
        if !is_lord(c) {
            return;
        }
        let Some(land) = land else {
            gui::text_disabled("Reading the game's provinces and estates...");
            return;
        };

        gui::separator_text("Province and estates");
        let governed = t.governors().into_iter().find(|(id, _)| *id == c.id).map(|(_, p)| p).unwrap_or_default();
        let why = match c {
            c if c.leader => "It leads its faction: it governs no province",
            c if c.force.is_some() => "It leads a force: a governor leads none",
            _ => "The province it governs, one its faction has a settlement in. It takes the place of the faction's governor there",
        };
        let row = styled::inspector_row("Governs", why);
        let none = "No province";
        let now = if governed.is_empty() { none.to_owned() } else { format!("{}  {governed}", land.lands.province(&governed)) };
        let items = || std::iter::once(Item { key: String::new(), name: none.to_owned() }).chain(land.provinces(&c.faction)).collect();
        // One who may govern no more can still be told to stop.
        gui::begin_disabled(governed.is_empty() && (c.leader || c.force.is_some()));
        if let Some(p) = picker(&mut self.filters, "character_governs", &now, items, row.width)
            && p != governed
        {
            acts.push(LordAct::Govern(p));
        }
        gui::end_disabled();
        self.held_rows(land, c, &t.held_estates(), acts);
    }

    fn experience_row(&mut self, ranks: &[u32], c: &TableCharacter, now: u32, acts: &mut Vec<LordAct>) {
        let rank = ranks.iter().filter(|r| **r <= now).count();
        let next = ranks.iter().find(|r| **r > now).map_or(String::new(), |r| format!(", the next at {r}"));
        let row = styled::inspector_row("Experience", &format!("It starts at rank {rank}{next}"));
        let most = ranks.last().copied().unwrap_or(100).max(now) as i32;
        let mut v = self.ui.experience.as_ref().filter(|(id, _)| *id == c.id).map_or(now as i32, |x| x.1);
        gui::set_next_item_width(row.width);
        if gui::slider_int("##character_experience", &mut v, 0, most) {
            self.ui.experience = Some((c.id.clone(), v));
        }
        if !gui::is_item_active()
            && let Some((_, v)) = self.ui.experience.take_if(|(id, _)| *id == c.id)
        {
            acts.push(LordAct::Experience(v.max(0) as u32));
        }
    }

    fn skill_rows(&mut self, shown: &Shown, c: &TableCharacter, has: &[(String, u32)], acts: &mut Vec<LordAct>) {
        let lists = self.lists.clone();
        let of = lists.lore.skills_of(&c.kind, shown.faction(c), c.male);
        let what = |background: bool| if background { "background" } else { "follower" };
        gui::separator_text("Skills");
        let button = gui::button_width(icons::X) + gui::item_spacing().x;
        for (key, level) in has {
            let known = lists.lore.skill(key);
            let fits = of.iter().any(|s| s.key == *key);
            let name = known.map_or(key.clone(), |s| format!("{}, {} (level {level})", s.name, what(s.background)));
            let colour = if fits || self.loading() { theme::text() } else { theme::warning() };
            gui::push_style_color(gui::COL_TEXT, gui::v4(colour[0], colour[1], colour[2], colour[3]));
            gui::selectable_sized(&format!("{name}##{key}"), false, 0, gui::v2(gui::content_region_avail().x - button, 0.0));
            gui::pop_style_color(1);
            if gui::is_item_hovered() {
                let why = if fits { "" } else { "\nNot one of its faction's characters'" };
                gui::set_tooltip(&format!("{key}{why}"));
            }
            gui::same_line();
            if styled::icon_button(icons::X, &format!("no_{key}"), "Start without it") {
                acts.push(LordAct::NoSkill(key.clone()));
            }
            let levels = known.map_or(1, |s| s.levels);
            if levels > 1 {
                let names: Vec<String> = (1..=levels).map(|l| l.to_string()).collect();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                let at = (*level as usize).checked_sub(1);
                if let Some(i) = styled::segmented(&format!("level_{key}"), &refs, at, gui::content_region_avail().x)
                    && Some(i) != at
                {
                    acts.push(LordAct::Skill(key.clone(), i as u32 + 1));
                }
            }
        }

        // With no room left, a background can still take the other's place.
        let has_background = has.iter().any(|(k, _)| lists.lore.skill(k).is_some_and(|s| s.background));
        let full = has.len() >= MAX_SKILLS;
        if full && !has_background {
            return;
        }
        let items = || {
            let others = of.iter().filter(|s| !has.iter().any(|(k, _)| *k == s.key) && (!full || s.background));
            others.map(|s| Item { key: s.key.clone(), name: format!("{}, {}  {}", s.name, what(s.background), s.key) }).collect()
        };
        let title = if full { "Change its background" } else { "Add a background or a follower" };
        if let Some(s) = picker(&mut self.filters, "character_skill", title, items, gui::content_region_avail().x) {
            acts.push(LordAct::Skill(s, 1));
        }
    }

    fn held_rows(&mut self, land: &Land, c: &TableCharacter, held: &[(Estate, String)], acts: &mut Vec<LordAct>) {
        let show = |estate: &Estate, width: f32, acts: &mut Vec<LordAct>| {
            let id = format!("{}{}{}", estate.region, estate.kind, estate.number);
            if gui::selectable_sized(&format!("{}  {}##{id}", icons::CASTLE, land.estate_label(estate)), false, 0, gui::v2(width, 0.0)) {
                acts.push(LordAct::Show(estate.region.clone()));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip("An estate it holds. Click: the page of its settlement");
            }
            id
        };
        if c.leader {
            // The leader has all that nobody else holds.
            let own: Vec<Estate> = land.estates(&c.faction).into_iter().filter(|e| !held.iter().any(|(h, _)| h == e)).collect();
            gui::text_wrapped(&format!("As its leader, it holds the {} estates of its faction given to nobody else.", own.len()));
            for estate in &own {
                show(estate, 0.0, acts);
            }
            return;
        }

        let button = gui::button_width(icons::X) + gui::item_spacing().x;
        for (estate, _) in held.iter().filter(|(_, id)| *id == c.id) {
            let id = show(estate, gui::content_region_avail().x - button, acts);
            gui::same_line();
            if styled::icon_button(icons::X, &format!("no_{id}"), "Give it back to its faction's leader") {
                acts.push(LordAct::GiveBack(estate.clone()));
            }
        }
        let theirs = || {
            let mut all = land.estates(&c.faction);
            all.retain(|e| !held.iter().any(|(h, id)| h == e && *id == c.id));
            all
        };
        let items = || theirs().iter().enumerate().map(|(i, e)| Item { key: i.to_string(), name: land.estate_label(e) }).collect();
        if let Some(i) = picker(&mut self.filters, "character_estate", "Give it an estate", items, gui::content_region_avail().x)
            && let Some(estate) = i.parse::<usize>().ok().and_then(|i| theirs().into_iter().nth(i))
        {
            acts.push(LordAct::Hold(estate));
        }
    }

    /// What is wrong with a character's skills.
    pub(crate) fn check_skills(&self, t: &CampaignTables, shown: &Shown, c: &TableCharacter) -> Vec<Finding> {
        let lore = &self.lists.lore;
        let has = if shown.lords { t.skills(&c.id) } else { vec![] };
        let mut out = vec![];
        if has.len() > MAX_SKILLS {
            out.push((false, format!("{} starts with {} skills: only {MAX_SKILLS} can be exported yet", self.name(c), has.len()), None));
        }
        let of = if has.is_empty() { vec![] } else { lore.skills_of(&c.kind, shown.faction(c), c.male) };
        for (key, _) in &has {
            if lore.skill(key).is_none() {
                out.push((true, format!("{}: the game has no skill {key}", self.name(c)), None));
            } else if !of.iter().any(|s| s.key == *key) {
                out.push((false, format!("{}: the characters of its faction have no {key}", self.name(c)), None));
            }
        }
        out
    }
}
