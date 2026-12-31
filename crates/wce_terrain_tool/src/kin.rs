//! The families and traits of the campaign start's characters: what the Inspector's page of a character and `terrain_army` do with them.
//! Every edit is of the start's tables (`wce_terrain::campaign_families`), a step of the map's history.

use wce_editor::editor::Editor;
use wce_editor::pickers::Item;
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::{CHARACTER_TABLES, GENERAL, NewCharacter, TableCharacter};
use wce_terrain::campaign_families::{Birth, Family, GROWN_UP, KIN_TABLES, Relative};
use wce_terrain_editor::MapDocument;

use crate::armies::{Armies, Cell, Shown};
use crate::armies_ui::picker;
use crate::factions_ui::person;

const NOBODY: &str = "Nobody";

pub fn birth_name(b: Birth) -> &'static str {
    match b {
        Birth::Own => "Own",
        Birth::Adopted => "Adopted",
        Birth::Bastard => "Bastard",
    }
}

/// Someone new in a character's family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKin {
    Son,
    Daughter,
    Spouse,
}

/// An edit asked for in a character's family and traits, done once the page is drawn.
pub enum KinAct {
    Age(u32),
    Parent(String, Birth),
    NoParent(bool),
    Child(String, Birth),
    Marry(String),
    Divorce,
    New(NewKin),
    Trait(String),
    NoTrait(String),
    Show(String),
}

fn family_of(e: &Editor, doc: DocumentId, shown: &Shown, id: &str) -> Family {
    let tables = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables);
    tables.map(|t| t.family(id, &shown.characters)).unwrap_or_default()
}

impl Armies {
    /// Does what the page asked. What to say of it.
    pub fn do_kin(&mut self, e: &mut Editor, doc: DocumentId, id: &str, act: KinAct) -> Result<String, String> {
        let name = |t: &mut Self, e: &Editor, id: &str| t.known(e, doc, id).map(|(_, c)| t.name(&c));
        let quiet = |r: Result<(), String>| r.map(|()| String::new());
        match act {
            KinAct::Age(age) => quiet(Self::edit(e, doc, "a character's age", |t| t.set_age(id, age))),
            KinAct::Parent(parent, birth) => quiet(Self::edit(e, doc, "a character's parent", |t| t.set_parent(id, &parent, birth))),
            KinAct::Child(child, birth) => quiet(Self::edit(e, doc, "a character's child", |t| t.set_parent(&child, id, birth))),
            KinAct::NoParent(male) => quiet(Self::edit(e, doc, "a character's parent", |t| {
                t.drop_parent(id, male);
                Ok(())
            })),
            KinAct::Marry(other) => {
                Self::edit(e, doc, "a marriage", |t| t.marry(id, &other))?;
                Ok(format!("{} and {} are married", name(self, e, id)?, name(self, e, &other)?))
            }
            KinAct::Divorce => quiet(Self::edit(e, doc, "no marriage", |t| {
                t.divorce(id);
                Ok(())
            })),
            KinAct::New(what) => self.new_kin(e, doc, id, what).map(|(_, said)| said),
            KinAct::Trait(level) => self.give_trait(e, doc, id, &level),
            KinAct::NoTrait(level) => quiet(Self::edit(e, doc, "a character's trait", |t| {
                t.drop_trait(id, &level);
                Ok(())
            })),
            KinAct::Show(other) => {
                self.selected = Some(other);
                Ok(String::new())
            }
        }
    }

    /// Someone new of a character's: a child of it and of who it is married to, or a wife or husband. Their id.
    pub fn new_kin(&mut self, e: &mut Editor, doc: DocumentId, id: &str, what: NewKin) -> Result<(String, String), String> {
        let (shown, c) = self.known(e, doc, id)?;
        if self.loading() {
            return Err("the game's lists are still being read".to_owned());
        }
        if c.kind != GENERAL {
            return Err("an agent has no family in the start".to_owned());
        }
        let family = family_of(e, doc, &shown, id);
        let spouse = family.spouse.as_ref().and_then(|s| shown.character(s));
        let youngest = [Some(&c), spouse].into_iter().flatten().filter(|p| p.alive).map(|p| p.age).min();
        let (female, age) = match what {
            NewKin::Spouse if spouse.is_some() => return Err("it is married".to_owned()),
            NewKin::Spouse if c.age < GROWN_UP => return Err(format!("it is under {GROWN_UP}")),
            NewKin::Spouse => (c.male, c.age.saturating_sub(3).max(GROWN_UP)),
            _ if youngest.unwrap_or(c.age) <= GROWN_UP => return Err("it is too young to have a child".to_owned()),
            _ => (what == NewKin::Daughter, youngest.unwrap_or(c.age).saturating_sub(20).min(30)),
        };

        let faction = shown.faction(&c).to_owned();
        self.draws += 1;
        // A name nobody of the faction has, if a few draws find one.
        let seed = self.draws.wrapping_add(id.parse().unwrap_or(0));
        let draw = |i: u64| self.lists.roster.draw_forename(&faction, !female, seed.wrapping_add(i << 32));
        let taken = |n: &String| shown.characters.iter().any(|o| o.faction == c.faction && o.names[0] == *n);
        let forename = (0..16).map(draw).find(|n| !taken(n)).unwrap_or_else(|| draw(0));
        let family_name = if what == NewKin::Spouse { String::new() } else { c.names[1].clone() };
        let new = NewCharacter {
            faction: c.faction.clone(),
            kind: GENERAL.to_owned(),
            names: [forename, family_name, String::new(), String::new()],
            age,
            female,
            party: c.party.clone(),
            ..Default::default()
        };
        let other = spouse.map(|s| s.id.clone());
        let title = match what {
            NewKin::Son => "a new son",
            NewKin::Daughter => "a new daughter",
            NewKin::Spouse => "a new spouse",
        };
        let made = Self::edit(e, doc, title, |t| {
            let made = t.add_character(&new)?;
            if what == NewKin::Spouse {
                t.marry(id, &made)?;
            } else {
                t.set_parent(&made, id, Birth::Own)?;
                if let Some(other) = &other {
                    t.set_parent(&made, other, Birth::Own)?;
                }
            }
            Ok(made)
        })?;
        let said = format!("{}, {title} of {}", self.lists.roster.full_name(&new.names), self.name(&c));
        Ok((made, said))
    }

    pub fn give_trait(&mut self, e: &mut Editor, doc: DocumentId, id: &str, level: &str) -> Result<String, String> {
        let (_, c) = self.known(e, doc, id)?;
        let lists = self.lists.clone();
        let known = lists.lore.trait_level(level).ok_or_else(|| format!("the game has no trait {level}"))?;
        if !lists.lore.traits_of(&c.kind).iter().any(|t| t.key == level) {
            return Err(format!("a {} has no {} ({level})", c.kind, known.name));
        }
        let not = lists.lore.against(level);
        Self::edit(e, doc, &format!("the trait {}", known.name), |t| t.give_trait(id, level, &not))?;
        Ok(format!("{} is {}", self.name(&c), known.name))
    }

    /// The Inspector's rows of a character's age, family and traits.
    pub(crate) fn kin_rows(&mut self, e: &Editor, doc: DocumentId, shown: &Shown, c: &TableCharacter, acts: &mut Vec<KinAct>) {
        let tip = if c.alive { "Years at the start" } else { "The one it died at" };
        let row = styled::inspector_row("Age", tip);
        let mut age = self.ui.age.as_ref().filter(|(id, _)| *id == c.id).map_or(c.age as i32, |a| a.1);
        gui::set_next_item_width(row.width);
        if gui::slider_int("##character_age", &mut age, 0, 90.max(c.age as i32)) {
            self.ui.age = Some((c.id.clone(), age));
        }
        if !gui::is_item_active()
            && let Some((_, age)) = self.ui.age.take_if(|(id, _)| *id == c.id)
        {
            acts.push(KinAct::Age(age.max(0) as u32));
        }

        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return };
        let revision = d.start_revision_of(&KIN_TABLES).max(d.start_revision_of(&CHARACTER_TABLES));
        let key = (doc, revision, c.id.clone());
        let page = match &self.kin {
            Some((k, page)) if *k == key => page.clone(),
            _ => {
                let traits = d.start_tables().map(|t| t.traits(&c.id)).unwrap_or_default();
                let page = std::sync::Arc::new((family_of(e, doc, shown, &c.id), traits));
                self.kin = Some((key, page.clone()));
                page
            }
        };
        if c.kind == GENERAL {
            self.family_rows(shown, c, &page.0, acts);
        }
        self.trait_rows(c, &page.1, acts);
    }

    fn family_rows(&mut self, shown: &Shown, c: &TableCharacter, family: &Family, acts: &mut Vec<KinAct>) {
        let lists = self.lists.clone();
        let label = |o: &TableCharacter| {
            let name = lists.roster.full_name(&o.names);
            person(if name.is_empty() { &o.id } else { &name }, o)
        };
        let of = |id: &str| shown.character(id).map_or(format!("? ({id})"), label);
        let kin = |fits: &dyn Fn(&TableCharacter) -> bool| {
            let mut men: Vec<&TableCharacter> =
                shown.characters.iter().filter(|o| o.faction == c.faction && o.kind == GENERAL && o.id != c.id && fits(o)).collect();
            men.sort_by_key(|o| std::cmp::Reverse(o.age));
            men.into_iter().map(|o| Item { key: o.id.clone(), name: format!("{}  {}", label(o), o.id) }).collect::<Vec<_>>()
        };
        let none = || Item { key: String::new(), name: NOBODY.to_owned() };
        let button = gui::button_width(icons::USER) + gui::item_spacing().x;
        let show = |id: Option<&str>, which: &str, acts: &mut Vec<KinAct>| {
            gui::same_line();
            if styled::icon_button_enabled(icons::USER, &format!("show_{which}"), id.is_some(), "Go to its page")
                && let Some(id) = id
            {
                acts.push(KinAct::Show(id.to_owned()));
            }
        };

        gui::separator_text("Family");
        for (male, title, parent) in [(true, "Father", &family.father), (false, "Mother", &family.mother)] {
            let row =
                styled::inspector_row(title, "Of its faction, and older. The game often has the father alone: the mother is his wife");
            let now = parent.as_ref().map_or(NOBODY.to_owned(), |p| of(&p.id));
            let older = |o: &TableCharacter| o.male == male && (!o.alive || !c.alive || o.age > c.age);
            let items = || std::iter::once(none()).chain(kin(&older)).collect();
            if let Some(p) = picker(&mut self.filters, &format!("character_{title}"), &now, items, row.width - button) {
                acts.push(if p.is_empty() { KinAct::NoParent(male) } else { KinAct::Parent(p, Birth::Own) });
            }
            show(parent.as_ref().map(|p| p.id.as_str()), title, acts);
            if let Some(Relative { id, birth }) = parent {
                const BIRTHS: [Birth; 3] = [Birth::Own, Birth::Adopted, Birth::Bastard];
                let at = BIRTHS.iter().position(|b| b == birth);
                let width = gui::content_region_avail().x;
                if let Some(i) = styled::segmented(&format!("birth_{title}"), &BIRTHS.map(birth_name), at, width)
                    && BIRTHS[i] != *birth
                {
                    acts.push(KinAct::Parent(id.clone(), BIRTHS[i]));
                }
            }
        }

        let row = styled::inspector_row(if c.male { "Wife" } else { "Husband" }, "Of its faction");
        let now = family.spouse.as_ref().map_or(NOBODY.to_owned(), |s| of(s));
        let items = || std::iter::once(none()).chain(kin(&|o| o.male != c.male && o.age >= GROWN_UP)).collect();
        if let Some(s) = picker(&mut self.filters, "character_spouse", &now, items, row.width - button) {
            acts.push(if s.is_empty() { KinAct::Divorce } else { KinAct::Marry(s) });
        }
        show(family.spouse.as_deref(), "spouse", acts);

        for child in &family.children {
            let how = if child.birth == Birth::Own { String::new() } else { format!(" ({})", birth_name(child.birth).to_lowercase()) };
            if gui::selectable(&format!("{}  {}{how}##child{}", icons::USER, of(&child.id), child.id), false, 0) {
                acts.push(KinAct::Show(child.id.clone()));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip("Its child. Click: its page, where its parents are changed");
            }
        }
        let younger = |o: &TableCharacter| {
            let has = family.children.iter().any(|k| k.id == o.id);
            !has && (!o.alive || !c.alive || o.age < c.age)
        };
        let width = gui::content_region_avail().x;
        if let Some(k) = picker(&mut self.filters, "character_child", "Add a child of the faction", || kin(&younger), width) {
            acts.push(KinAct::Child(k, Birth::Own));
        }

        let third = (width - 2.0 * gui::item_spacing().x) / 3.0;
        let ready = !self.loading();
        for (i, (new, name)) in [(NewKin::Son, "Son"), (NewKin::Daughter, "Daughter"), (NewKin::Spouse, "Spouse")].into_iter().enumerate() {
            if i > 0 {
                gui::same_line();
            }
            let enabled = ready && (new != NewKin::Spouse || family.spouse.is_none());
            let tip = "Someone new in the start, of its faction and off the map, with a name of the faction's";
            if styled::wide_button(&format!("{}  {name}", icons::PLUS), third, enabled, tip) {
                acts.push(KinAct::New(new));
            }
        }
    }

    fn trait_rows(&mut self, c: &TableCharacter, has: &[String], acts: &mut Vec<KinAct>) {
        let lists = self.lists.clone();
        gui::separator_text("Traits");
        let button = gui::button_width(icons::X) + gui::item_spacing().x;
        for key in has {
            let level = lists.lore.trait_level(key);
            let name = level.map_or(key.clone(), |l| format!("{} (level {})", l.name, l.level));
            gui::selectable_sized(&format!("{name}##{key}"), false, 0, gui::v2(gui::content_region_avail().x - button, 0.0));
            if gui::is_item_hovered() {
                gui::set_tooltip(key);
            }
            gui::same_line();
            if styled::icon_button(icons::X, &format!("no_{key}"), "Start without it") {
                acts.push(KinAct::NoTrait(key.clone()));
            }
        }
        let items = || {
            let others = lists.lore.traits_of(&c.kind).into_iter().filter(|l| !has.contains(&l.key));
            others.map(|l| Item { key: l.key.clone(), name: format!("{} (level {})  {}", l.name, l.level, l.key) }).collect()
        };
        let width = gui::content_region_avail().x;
        if let Some(t) = picker(&mut self.filters, "character_trait", "Add a trait", items, width) {
            acts.push(KinAct::Trait(t));
        }
    }

    /// What is wrong with the families and traits, of what the editor would not do itself.
    pub(crate) fn check_kin(&self, e: &Editor, doc: DocumentId, shown: &Shown) -> Vec<(bool, String, Option<Cell>)> {
        let Some(tables) = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables) else { return vec![] };
        let mut out = vec![];
        for c in shown.characters.iter() {
            let young = c.kind == GENERAL && c.age < GROWN_UP;
            let family = if young { tables.family(&c.id, &shown.characters) } else { Family::default() };
            for p in [&family.father, &family.mother].into_iter().flatten() {
                let Some(parent) = shown.character(&p.id) else { continue };
                if parent.progenitor && p.birth == Birth::Adopted && !tables.adopts_young() {
                    let text = "founds its family and adopts a child under";
                    out.push((true, format!("{} {text} {GROWN_UP}, {}: the game crashes", self.name(parent), self.name(c)), None));
                }
            }
            if !self.lists.lore.is_read() {
                continue;
            }
            out.extend(self.check_skills(tables, shown, c));
            for level in tables.traits(&c.id) {
                if self.lists.lore.trait_level(&level).is_none() {
                    out.push((true, format!("{}: the game has no trait {level}", self.name(c)), None));
                }
            }
        }
        out
    }
}
