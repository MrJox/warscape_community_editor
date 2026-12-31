//! The families and traits of a campaign start's characters, read from and edited in its tables ([`CampaignTables`]).
//!
//! `start_pos_family_relationships` says of a character that it is another's `child` (own, adopted or a bastard) or `spouse`. In the
//! game's own campaigns a character has one father and one mother at most (the mother often left out: she is the father's wife) and one
//! spouse, all of its faction. `start_pos_character_traits` has a row for each trait, by the level it has.

use crate::campaign_characters::{TableCharacter, text, truth};
use crate::campaign_factions::set_flag;
use crate::campaign_start::CampaignTables;

const FAMILY: &str = "start_pos_family_relationships";
const TRAITS: &str = "start_pos_character_traits";

/// The tables a character's family and traits are read from, with its own ([`crate::campaign_characters::CHARACTER_TABLES`]).
pub const KIN_TABLES: [&str; 2] = [FAMILY, TRAITS];

const CHILD: &str = "child";
const SPOUSE: &str = "spouse";

/// The age a character is grown up at. Attila crashes when one flagged as its family's `progenitor` adopts a younger one
/// ([`CampaignTables::adopts_young`]).
pub const GROWN_UP: u32 = 16;

/// How a child is its parent's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Birth {
    #[default]
    Own,
    Adopted,
    Bastard,
}

/// Another character in its family, by id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relative {
    pub id: String,
    pub birth: Birth,
}

/// A character's nearest family.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Family {
    pub father: Option<Relative>,
    pub mother: Option<Relative>,
    pub spouse: Option<String>,
    pub children: Vec<Relative>,
}

/// A row: who, to whom, whether as a child, and how.
struct Row {
    at: usize,
    character: String,
    related: String,
    child: bool,
    birth: Birth,
}

impl CampaignTables {
    fn family_rows(&self) -> Vec<Row> {
        self.rows(FAMILY)
            .map(|(t, i)| Row {
                at: i,
                character: text(t, i, "character"),
                related: text(t, i, "related_to"),
                child: text(t, i, "relationship") == CHILD,
                birth: match (truth(&text(t, i, "adopted")), truth(&text(t, i, "bastard"))) {
                    (true, _) => Birth::Adopted,
                    (_, true) => Birth::Bastard,
                    _ => Birth::Own,
                },
            })
            .collect()
    }

    /// A character's nearest family. `all`: the characters.
    #[must_use]
    pub fn family(&self, id: &str, all: &[TableCharacter]) -> Family {
        let mut out = Family::default();
        for r in self.family_rows() {
            match (r.character == id, r.related == id, r.child) {
                (true, _, true) => {
                    let male = all.iter().find(|c| c.id == r.related).is_none_or(|c| c.male);
                    let place = if male { &mut out.father } else { &mut out.mother };
                    place.get_or_insert(Relative { id: r.related, birth: r.birth });
                }
                (_, true, true) => out.children.push(Relative { id: r.character, birth: r.birth }),
                (true, _, false) => out.spouse = out.spouse.or(Some(r.related)),
                (_, true, false) => out.spouse = out.spouse.or(Some(r.character)),
                _ => {}
            }
        }
        out
    }

    fn drop_family(&mut self, gone: impl Fn(&Row) -> bool) {
        let rows: Vec<usize> = self.family_rows().iter().filter(|r| gone(r)).map(|r| r.at).collect();
        if let Some(t) = self.tables.get_mut(FAMILY) {
            rows.into_iter().rev().for_each(|i| {
                t.remove(i);
            });
        }
    }

    fn push_family(&mut self, character: &str, related: &str, relationship: &str, birth: Birth) {
        let own = |v: &str| v.to_owned();
        let flag = |on| own(if on { "1" } else { "0" });
        self.table_mut(FAMILY).push(&[
            ("adopted", flag(birth == Birth::Adopted)),
            ("bastard", flag(birth == Birth::Bastard)),
            ("character", own(character)),
            ("related_to", own(related)),
            ("relationship", own(relationship)),
        ]);
    }

    /// Whether the founder of a family can adopt a child under [`GROWN_UP`]. Attila gives the child the founder's family name before
    /// the young have a character, and crashes; in Thrones of Britannia they all have one (its own start has such an adoption).
    #[must_use]
    pub fn adopts_young(&self) -> bool {
        self.has_lords()
    }

    /// Gives a character a parent, in place of the father or mother it has.
    ///
    /// # Errors
    ///
    /// The two can't be: why.
    pub fn set_parent(&mut self, child: &str, parent: &str, birth: Birth) -> Result<(), String> {
        let (c, p) = (self.character(child)?, self.character(parent)?);
        if c.faction != p.faction {
            return Err("a family is of one faction".to_owned());
        }
        // The age of the dead is the one they died at: nothing says when.
        if c.alive && p.alive && p.age <= c.age {
            return Err(format!("a parent of {} can't be {} years old", c.age, p.age));
        }
        if self.is_descendant(parent, child) {
            return Err("it descends from its child".to_owned());
        }
        if p.progenitor && birth == Birth::Adopted && c.age < GROWN_UP && !self.adopts_young() {
            return Err(format!("the founder of a family can't adopt a child under {GROWN_UP}: the game crashes"));
        }

        let now = self.family_rows().into_iter().find(|r| r.child && r.character == child && r.related == parent);
        if let Some(row) = now {
            let t = self.table_mut(FAMILY);
            set_flag(t, row.at, "adopted", birth == Birth::Adopted);
            set_flag(t, row.at, "bastard", birth == Birth::Bastard);
            return Ok(());
        }
        self.drop_parent(child, p.male);
        self.push_family(child, parent, CHILD, birth);
        Ok(())
    }

    /// Takes a character's father (`male`) or mother from it.
    pub fn drop_parent(&mut self, child: &str, male: bool) {
        let all = self.characters();
        let is = |id: &str| all.iter().find(|c| c.id == id).is_none_or(|c| c.male) == male;
        self.drop_family(|r| r.child && r.character == child && is(&r.related));
    }

    /// Whether `id` descends from `from`.
    fn is_descendant(&self, id: &str, from: &str) -> bool {
        let rows = self.family_rows();
        let (mut seen, mut next) = (std::collections::HashSet::new(), vec![id.to_owned()]);
        while let Some(at) = next.pop() {
            if at == from {
                return true;
            }
            if seen.insert(at.clone()) {
                next.extend(rows.iter().filter(|r| r.child && r.character == at).map(|r| r.related.clone()));
            }
        }
        false
    }

    /// Marries two characters. Who either was married to is no more.
    ///
    /// # Errors
    ///
    /// The two can't be: why.
    pub fn marry(&mut self, a: &str, b: &str) -> Result<(), String> {
        let (x, y) = (self.character(a)?, self.character(b)?);
        if x.faction != y.faction {
            return Err("a family is of one faction".to_owned());
        }
        if x.male == y.male {
            return Err("the game's marriages are of a man and a woman".to_owned());
        }
        if self.is_descendant(a, b) || self.is_descendant(b, a) {
            return Err("one descends from the other".to_owned());
        }
        self.divorce(a);
        self.divorce(b);
        self.push_family(a, b, SPOUSE, Birth::Own);
        Ok(())
    }

    /// Unties a character's marriage.
    pub fn divorce(&mut self, id: &str) {
        self.drop_family(|r| !r.child && (r.character == id || r.related == id));
    }

    /// Changes a character's age. The dead have the one they died at.
    ///
    /// # Errors
    ///
    /// Its family or its place would not have it so: why.
    pub fn set_age(&mut self, id: &str, age: u32) -> Result<(), String> {
        let all = self.characters();
        let c = all.iter().find(|c| c.id == id).ok_or_else(|| format!("no character {id} in the start"))?;
        let family = self.family(id, &all);
        let living = |r: &str| all.iter().find(|c| c.id == r && c.alive && c.id != id).map(|c| c.age);
        let grown = c.force.is_some() || c.leader || c.kind != crate::campaign_characters::GENERAL;
        if grown && age < GROWN_UP && c.age >= GROWN_UP {
            return Err(format!("it leads or serves: it can't be under {GROWN_UP}"));
        }
        if c.alive {
            let eldest = family.children.iter().filter_map(|r| living(&r.id)).max();
            if let Some(eldest) = eldest.filter(|e| age <= *e) {
                return Err(format!("it has a child of {eldest}"));
            }
            let parents = [&family.father, &family.mother].into_iter().flatten();
            if let Some(youngest) = parents.filter_map(|r| living(&r.id)).min().filter(|p| age >= *p) {
                return Err(format!("it has a parent of {youngest}"));
            }
        }
        self.set_character(id, &[("Age", &age.to_string())])
    }

    /// The traits a character starts with: the level of each.
    #[must_use]
    pub fn traits(&self, id: &str) -> Vec<String> {
        let own = self.rows(TRAITS).filter(|(t, i)| t.get(*i, "character_id").as_deref() == Some(id));
        own.map(|(t, i)| text(t, i, "trait_level")).collect()
    }

    /// Gives a character a trait's level, in place of `others`: the trait's other levels and what it can't be with.
    ///
    /// # Errors
    ///
    /// There is no such character.
    pub fn give_trait(&mut self, id: &str, level: &str, others: &[String]) -> Result<(), String> {
        self.character(id)?;
        others.iter().filter(|o| *o != level).for_each(|o| self.drop_trait(id, o));
        if !self.traits(id).iter().any(|l| l == level) {
            let row = self.new_id(TRAITS, "id");
            self.table_mut(TRAITS).push(&[("character_id", id.to_owned()), ("id", row), ("trait_level", level.to_owned())]);
        }
        Ok(())
    }

    pub fn drop_trait(&mut self, id: &str, level: &str) {
        if let Some(t) = self.tables.get_mut(TRAITS) {
            t.retain(|t, i| text(t, i, "character_id") != id || text(t, i, "trait_level") != level);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaign_characters::NewCharacter;
    use crate::table_xml::TableXml;

    /// A father, a mother, a son and a man of another faction; their ids.
    fn tables() -> (CampaignTables, [String; 4]) {
        let mut factions = TableXml::new("start_pos_factions");
        for id in ["1", "2"] {
            factions.push(&[("ID", id.to_owned()), ("faction", format!("f{id}"))]);
        }
        let mut t = CampaignTables { tables: [("start_pos_factions".to_owned(), factions)].into(), ..Default::default() };
        let mut add = |faction: &str, age, female| {
            let new = NewCharacter { faction: faction.to_owned(), kind: "general".to_owned(), age, female, ..Default::default() };
            t.add_character(&new).unwrap()
        };
        let ids = [add("1", 40, false), add("1", 35, true), add("1", 14, false), add("2", 50, false)];
        (t, ids)
    }

    #[test]
    fn a_child_has_a_father_and_a_mother() {
        let (mut t, [father, mother, son, other]) = tables();
        t.set_parent(&son, &father, Birth::Own).unwrap();
        t.set_parent(&son, &mother, Birth::Own).unwrap();
        t.set_parent(&son, &father, Birth::Bastard).unwrap();
        t.marry(&father, &mother).unwrap();
        let all = t.characters();
        let f = t.family(&son, &all);
        assert_eq!(f.father, Some(Relative { id: father.clone(), birth: Birth::Bastard }));
        assert_eq!(f.mother, Some(Relative { id: mother.clone(), birth: Birth::Own }));
        assert_eq!(t.family(&mother, &all).spouse.as_ref(), Some(&father));
        assert_eq!(t.family(&father, &all).children.len(), 1);
        assert_eq!(t.tables[FAMILY].len(), 3);

        assert!(t.set_parent(&father, &son, Birth::Own).is_err() && t.set_parent(&son, &other, Birth::Own).is_err());
        assert!(t.marry(&father, &son).is_err() && t.marry(&mother, &son).is_err());
        assert!(t.set_age(&son, 38).is_err() && t.set_age(&father, 14).is_err() && t.set_age(&son, 20).is_ok());
        t.drop_parent(&son, false);
        t.divorce(&father);
        assert_eq!(t.tables[FAMILY].len(), 1);
    }

    #[test]
    fn a_trait_has_one_level() {
        let (mut t, [father, mother, ..]) = tables();
        let levels = ["brave_1".to_owned(), "brave_2".to_owned(), "coward_1".to_owned()];
        t.give_trait(&father, "brave_1", &levels).unwrap();
        t.give_trait(&mother, "brave_1", &levels).unwrap();
        t.give_trait(&father, "brave_2", &levels).unwrap();
        assert_eq!((t.traits(&father), t.traits(&mother)), (vec!["brave_2".to_owned()], vec!["brave_1".to_owned()]));
        t.drop_trait(&father, "brave_2");
        assert_eq!((t.traits(&father).len(), t.traits(&mother).len()), (0, 1));
    }
}
