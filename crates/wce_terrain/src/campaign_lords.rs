//! What only the characters of Thrones of Britannia start with, read from and edited in its tables ([`CampaignTables`]): their
//! experience (`start_pos_characters.xp`), their skills (a background and a follower: `start_pos_character_skills`), the province each
//! governor has (`start_pos_governors`) and who holds the estates of the regions' buildings (`start_pos_character_estates`: a row for
//! those that aren't of the leader of the region's owner). What the game's start never does is refused where it is asked for.

use crate::campaign_characters::{GENERAL, text};
use crate::campaign_settlements::ESTATES;
use crate::campaign_start::{CampaignTables, GOVERNORS, SKILLS};

/// The most skills of a character that rpfm's generator can write: what the game's own start has. The game itself takes any number.
pub const MAX_SKILLS: usize = 2;

/// The tables these are in, but for the experience.
pub const LORD_TABLES: [&str; 3] = [SKILLS, GOVERNORS, ESTATES];

/// An estate a region's buildings give.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Estate {
    pub region: String,

    /// Its key in `estates`.
    pub kind: String,

    /// Its place among those of its kind in the region, from 1.
    pub number: u32,
}

impl CampaignTables {
    /// Whether the game's starts have what this module edits.
    #[must_use]
    pub fn has_lords(&self) -> bool {
        LORD_TABLES.iter().all(|t| !self.lacking.contains(t))
    }

    fn living(&self, id: &str) -> Result<crate::campaign_characters::TableCharacter, String> {
        let c = self.character(id)?;
        if c.alive { Ok(c) } else { Err("it is dead when the campaign starts".to_owned()) }
    }

    #[must_use]
    pub fn experience(&self, id: &str) -> u32 {
        let row = self.row_of("start_pos_characters", "ID", id);
        row.and_then(|i| text(&self.tables["start_pos_characters"], i, "xp").parse().ok()).unwrap_or(0)
    }

    /// # Errors
    ///
    /// There is no such living character, or the game's starts have none.
    pub fn set_experience(&mut self, id: &str, experience: u32) -> Result<(), String> {
        self.has_table(SKILLS, "experience")?;
        self.living(id)?;
        self.set_character(id, &[("xp", &experience.to_string())])
    }

    /// A character's skills and their levels, in the table's order.
    #[must_use]
    pub fn skills(&self, id: &str) -> Vec<(String, u32)> {
        let own = self.rows(SKILLS).filter(|(t, i)| text(t, *i, "id") == id);
        own.map(|(t, i)| (text(t, i, "skill"), text(t, i, "level").parse().unwrap_or(0))).collect()
    }

    /// Gives a character a skill, or another level of one it has, in place of `others`.
    ///
    /// # Errors
    ///
    /// There is no such living character, or it has as many as can be exported.
    pub fn give_skill(&mut self, id: &str, skill: &str, level: u32, others: &[String]) -> Result<(), String> {
        self.has_table(SKILLS, "skills")?;
        self.living(id)?;
        others.iter().filter(|o| *o != skill).for_each(|o| self.drop_skill(id, o));
        let own = |t: &crate::table_xml::TableXml, i: usize| text(t, i, "id") == id && text(t, i, "skill") == skill;
        let row = self.rows(SKILLS).find(|(t, i)| own(t, *i)).map(|(_, i)| i);
        if row.is_none() && self.skills(id).len() >= MAX_SKILLS {
            return Err(format!("only {MAX_SKILLS} skills of a character can be exported yet"));
        }
        let (t, level) = (self.table_mut(SKILLS), level.to_string());
        match row {
            Some(row) => t.set(row, "level", &level),
            None => {
                t.push(&[("id", id.to_owned()), ("level", level), ("skill", skill.to_owned())]);
            }
        }
        Ok(())
    }

    pub fn drop_skill(&mut self, id: &str, skill: &str) {
        if let Some(t) = self.tables.get_mut(SKILLS) {
            t.retain(|t, i| text(t, i, "id") != id || text(t, i, "skill") != skill);
        }
    }

    /// The governors and their provinces.
    #[must_use]
    pub fn governors(&self) -> Vec<(String, String)> {
        self.rows(GOVERNORS).map(|(t, i)| (text(t, i, "character"), text(t, i, "province"))).collect()
    }

    /// Makes a character the governor of a province, in place of its faction's one there (empty: of none).
    ///
    /// # Errors
    ///
    /// It can't be one: why.
    pub fn set_governor(&mut self, id: &str, province: &str) -> Result<(), String> {
        self.has_table(GOVERNORS, "governors")?;
        let c = self.living(id)?;
        if !province.is_empty() {
            if c.kind != GENERAL || !c.male {
                return Err("the game's governors are generals, and men".to_owned());
            }
            if c.leader {
                return Err("it leads its faction: it governs no province".to_owned());
            }
            if let Some(force) = c.force {
                return Err(format!("it leads a {}: a governor leads none", force.name()));
            }
        }

        let of = |character: &str| self.character(character).map(|c| c.faction).unwrap_or_default();
        let there = |(character, p): &(String, String)| p == province && of(character) == c.faction;
        let was: Vec<String> = self.governors().into_iter().filter(there).map(|(character, _)| character).collect();
        for character in was.iter().map(String::as_str).chain([id]) {
            self.drop_rows(GOVERNORS, "character", character);
        }
        if !province.is_empty() {
            self.table_mut(GOVERNORS).push(&[("character", id.to_owned()), ("province", province.to_owned())]);
        }
        Ok(())
    }

    /// The estates that aren't of the leader of their region's owner, and who holds each.
    #[must_use]
    pub fn held_estates(&self) -> Vec<(Estate, String)> {
        let estate = |(t, i)| {
            let number = text(t, i, "number").parse().unwrap_or(0);
            (Estate { region: text(t, i, "region"), kind: text(t, i, "estate_type"), number }, text(t, i, "character"))
        };
        self.rows(ESTATES).map(estate).collect()
    }

    /// Gives an estate to a character of its region's owner (none, or its leader: to the leader).
    ///
    /// # Errors
    ///
    /// It can't hold one: why.
    pub fn give_estate(&mut self, estate: &Estate, to: Option<&str>) -> Result<(), String> {
        self.has_table(ESTATES, "estates")?;
        let owner = self.table_settlement(&estate.region)?.owner;
        let holder = to.map(|id| self.living(id)).transpose()?;
        if let Some(c) = &holder {
            if c.faction != owner {
                return Err("it is not of the faction the region is of".to_owned());
            }
            if c.kind != GENERAL || !c.male {
                return Err("the game's estates are held by generals, and men".to_owned());
            }
        }

        self.drop_estates(&estate.region, |e| e != estate);
        if let Some(c) = holder.filter(|c| !c.leader) {
            self.table_mut(ESTATES).push(&[
                ("character", c.id),
                ("estate_type", estate.kind.clone()),
                ("number", estate.number.to_string()),
                ("region", estate.region.clone()),
            ]);
        }
        Ok(())
    }

    /// Drops who holds the estates of a region that `keep` doesn't keep: they are its owner's leader's, or are no more.
    pub fn drop_estates(&mut self, region: &str, keep: impl Fn(&Estate) -> bool) {
        let gone: Vec<bool> = self.held_estates().iter().map(|(e, _)| e.region == region && !keep(e)).collect();
        if gone.contains(&true)
            && let Some(t) = self.tables.get_mut(ESTATES)
        {
            t.retain(|_, i| !gone[i]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> CampaignTables {
        let mut t = CampaignTables { campaign: "test".to_owned(), ..Default::default() };
        let mut push = |table: &str, row: &[(&str, &str)]| {
            t.table_mut(table).push(&row.iter().map(|(c, v)| (*c, (*v).to_owned())).collect::<Vec<_>>());
        };
        push("start_pos_factions", &[("ID", "1"), ("faction", "wessex")]);
        push("start_pos_factions", &[("ID", "2"), ("faction", "mercia")]);
        push("start_pos_regions", &[("id", "10"), ("owning_faction", "1"), ("region", "bath")]);
        push("start_pos_settlements", &[("id", "20"), ("region", "10")]);
        for (id, faction, post, male, died) in [
            ("100", "1", "faction_leader", "1", ""),
            ("101", "1", "", "1", ""),
            ("102", "1", "", "1", ""),
            ("103", "1", "", "0", ""),
            ("104", "2", "", "1", ""),
            ("105", "1", "", "1", "natural"),
        ] {
            push(
                "start_pos_characters",
                &[
                    ("ID", id),
                    ("Type", GENERAL),
                    ("faction", faction),
                    ("is_male", male),
                    ("ministerial_position", post),
                    ("death_type", died),
                    ("xp", "0"),
                ],
            );
        }
        t
    }

    #[test]
    fn a_province_has_one_governor_of_a_faction() {
        let mut t = tables();
        t.set_governor("101", "somerset").unwrap();
        t.set_governor("104", "somerset").unwrap();
        t.set_governor("102", "somerset").unwrap();
        let pair = |c: &str, p: &str| (c.to_owned(), p.to_owned());
        assert_eq!(t.governors(), [pair("104", "somerset"), pair("102", "somerset")]);
        t.set_governor("102", "dorset").unwrap();
        assert_eq!(t.governors(), [pair("104", "somerset"), pair("102", "dorset")]);
        t.set_governor("102", "").unwrap();
        assert_eq!(t.governors(), [pair("104", "somerset")]);
        assert!(["100", "103", "105"].iter().all(|id| t.set_governor(id, "dorset").is_err()));
    }

    #[test]
    fn a_governor_leads_no_army() {
        let mut t = tables();
        t.set_governor("101", "somerset").unwrap();
        let army = crate::campaign_characters::ForceKind::Army;
        assert!(t.add_units("101", army, &["fyrd".to_owned()]).is_err());
        t.add_units("102", army, &["fyrd".to_owned()]).unwrap();
        assert!(t.set_governor("102", "dorset").is_err());
    }

    #[test]
    fn an_estate_without_a_row_is_the_leaders() {
        let mut t = tables();
        let farm = |number| Estate { region: "bath".to_owned(), kind: "farm".to_owned(), number };
        t.give_estate(&farm(1), Some("101")).unwrap();
        t.give_estate(&farm(2), Some("101")).unwrap();
        t.give_estate(&farm(1), Some("102")).unwrap();
        assert_eq!(t.held_estates(), [(farm(2), "101".to_owned()), (farm(1), "102".to_owned())]);
        t.give_estate(&farm(1), Some("100")).unwrap();
        assert_eq!(t.held_estates(), [(farm(2), "101".to_owned())]);
        assert!(["103", "104", "105"].iter().all(|id| t.give_estate(&farm(1), Some(id)).is_err()));
        t.drop_estates("bath", |e| e.number == 1);
        assert_eq!(t.held_estates(), []);
    }

    #[test]
    fn a_character_has_room_for_two_skills() {
        let mut t = tables();
        t.give_skill("101", "warrior", 1, &[]).unwrap();
        t.give_skill("101", "bard", 1, &[]).unwrap();
        assert!(t.give_skill("101", "scribe", 1, &[]).is_err());
        t.give_skill("101", "bard", 3, &[]).unwrap();
        t.give_skill("101", "farmer", 1, &["warrior".to_owned()]).unwrap();
        assert_eq!(t.skills("101"), [("bard".to_owned(), 3), ("farmer".to_owned(), 1)]);
        t.set_experience("101", 25).unwrap();
        assert_eq!((t.experience("101"), t.experience("102")), (25, 0));
        t.lacking.insert(SKILLS);
        assert!(!t.has_lords() && t.set_experience("101", 1).is_err());
    }
}
