//! The provinces and names of a campaign's settlements: what the Inspector and `terrain_settlement` do with them. Every edit is of the
//! start's tables (`wce_terrain::campaign_provinces`), a step of the map's history; Export writes the game's files of them
//! (`wce_terrain_io::attila::lands`).

use std::collections::BTreeMap;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_provinces::NAME_TABLES;
use wce_terrain::campaign_settlements::TableSettlement;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::lands::{Lands, battle_text, province_text, region_text, settlement_text};

use crate::settlements::{Settlements, Table};

/// What of a settlement has a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Named {
    Settlement,
    Region,
    Province,
}

/// A province's settlements, in the tables' order.
pub fn settlements_of<'a>(table: &'a Table, lands: &Lands, province: &str) -> Vec<&'a TableSettlement> {
    table.all.iter().filter(|s| lands.province_of(&s.region) == Some(province)).collect()
}

/// The campaign's provinces by key, with how many settlements each has: those of its settlements, those the game has them in and those
/// made.
pub fn provinces_of(table: &Table, lands: &Lands) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for s in &table.all {
        if let Some(p) = lands.game_province_of(&s.region) {
            out.entry(p.to_owned()).or_default();
        }
        if let Some(p) = lands.province_of(&s.region) {
            *out.entry(p.to_owned()).or_default() += 1;
        }
    }
    out
}

/// A letter without its accent, as keys are written.
fn plain(c: char) -> char {
    const LETTERS: [(char, &str); 8] =
        [('a', "áàâäãåā"), ('e', "éèêëē"), ('i', "íìîïī"), ('o', "óòôöõøō"), ('u', "úùûüū"), ('n', "ñ"), ('c', "ç"), ('y', "ýÿ")];
    LETTERS.iter().find(|(_, of)| of.contains(c)).map_or(c, |(to, _)| *to)
}

/// A name as the end of a key.
pub fn key_words(name: &str) -> String {
    let words: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| w.chars().map(plain).filter(char::is_ascii_alphanumeric).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() { "new".to_owned() } else { words.join("_") }
}

/// A key for a province called `name`, like the one of `like` (`att_prov_italia`) and no other's.
pub fn new_key(lands: &Lands, like: &str, name: &str) -> String {
    const MARK: &str = "_prov_";
    let prefix = like.find(MARK).map_or("wce_prov_", |i| &like[..i + MARK.len()]);
    let key = format!("{prefix}{}", key_words(name));
    let numbered = (2..).map(|n| format!("{key}_{n}"));
    std::iter::once(key.clone()).chain(numbered).find(|k| !lands.has_province(k)).unwrap_or(key)
}

impl Settlements {
    /// The names and provinces as the map's tables have them.
    pub fn lands(&mut self, e: &Editor, doc: DocumentId) -> Arc<Lands> {
        let Some((d, tables)) = e.docs.find_as::<MapDocument>(doc).and_then(|d| Some((d, d.start_tables()?))) else {
            return self.game_lands.clone();
        };
        let key = (doc, d.start_revision_of(&NAME_TABLES));
        match &self.lands {
            Some((k, lands)) if *k == key => lands.clone(),
            _ => {
                let lands = Arc::new(self.game_lands.with(tables));
                wce_foundation::wce_prof!("start.lands");
                self.lands = Some((key, lands.clone()));
                lands
            }
        }
    }

    fn land_of(&mut self, e: &Editor, doc: DocumentId, region: &str) -> Result<(Arc<Table>, Arc<Lands>, TableSettlement), String> {
        let (table, s) = self.known(e, doc, region)?;
        let lands = self.lands(e, doc);
        if !lands.is_read() {
            return Err("the game's provinces are still being read".to_owned());
        }
        Ok((table, lands, s))
    }

    /// Renames a settlement, its region or its province (empty: the game's own name again). A region called as its settlement keeps being.
    pub fn rename(&mut self, e: &mut Editor, doc: DocumentId, region: &str, what: Named, name: &str) -> Result<String, String> {
        let (_, lands, s) = self.land_of(e, doc, region)?;
        let own = settlement_text(region, &s.region_id);
        let (was, mut keys) = match what {
            Named::Settlement => (lands.settlement(region, &s.region_id), vec![own]),
            Named::Region => (lands.region(region), vec![region_text(region)]),
            Named::Province => {
                let p = lands.province_of(region).ok_or("the region is in no province")?;
                (lands.province(p), vec![province_text(p)])
            }
        };
        if what == Named::Settlement && lands.region(region) == was {
            keys.push(region_text(region));
        }
        // The game's own names in battle are often another form of the region's: only one that is the same follows it.
        let battle = battle_text(region);
        if what != Named::Province && keys.contains(&region_text(region)) && lands.text(&battle) == Some(&lands.region(region)) {
            keys.push(battle);
        }
        let name = name.trim();
        if keys.iter().any(|k| name.is_empty() && lands.game_text(k).is_none()) {
            return Err("a name is needed: the game has none for it".to_owned());
        }

        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start(&format!("rename {was}"), |t| {
            for key in &keys {
                t.rename(key, (!name.is_empty() && lands.game_text(key) != Some(name)).then_some(name));
            }
            Ok(())
        })?;
        Ok(if name.is_empty() { format!("{was} has the game's name again") } else { format!("{was} is now {name}") })
    }

    /// Moves a settlement's region to another province. A made province left with none goes.
    pub fn move_to_province(&mut self, e: &mut Editor, doc: DocumentId, region: &str, province: &str) -> Result<String, String> {
        let (table, lands, _) = self.land_of(e, doc, region)?;
        let was = lands.province_of(region).map(str::to_owned);
        if was.as_deref() == Some(province) {
            return Ok(String::new());
        }
        if !provinces_of(&table, &lands).contains_key(province) {
            return Err(format!("the campaign has no province {province}"));
        }
        let most = lands.most_regions();
        if settlements_of(&table, &lands, province).len() >= most {
            return Err(format!("{} has {most} regions, the most a province takes", lands.province(province)));
        }

        let emptied = was.filter(|w| lands.is_made(w) && settlements_of(&table, &lands, w).len() == 1);
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start(&format!("{} to another province", lands.region(region)), |t| {
            t.move_region(region, (lands.game_province_of(region) != Some(province)).then_some(province));
            if let Some(key) = &emptied {
                t.unmake_province(key, &province_text(key));
            }
            Ok(())
        })?;
        let said = format!("{} is now in {}", lands.region(region), lands.province(province));
        let lands = self.lands(e, doc);
        Ok(match self.main_towns(&table, &lands, province) {
            1 => said,
            0 => format!("{said}, which has no main town"),
            n => format!("{said}, which has {n} main towns"),
        })
    }

    /// Makes a province of a settlement's region alone, called `name`, with the mercenaries and seasons of the one it was in.
    pub fn make_province(&mut self, e: &mut Editor, doc: DocumentId, region: &str, name: &str) -> Result<String, String> {
        let (table, lands, _) = self.land_of(e, doc, region)?;
        let was = lands.province_of(region).ok_or("the region is in no province")?.to_owned();
        if settlements_of(&table, &lands, &was).len() == 1 {
            return Err(format!("{} has no other region: rename it", lands.province(&was)));
        }
        let name = if name.trim().is_empty() { lands.region(region) } else { name.trim().to_owned() };
        let key = new_key(&lands, &was, &name);
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start(&format!("new province {name}"), |t| {
            let rows = lands.rows_like(&was, t);
            t.make_province(&key, &rows);
            t.rename(&province_text(&key), Some(&name));
            t.move_region(region, Some(&key));
            Ok(())
        })?;
        Ok(format!("{} is a province of its own, {name} ({key})", lands.region(region)))
    }

    /// How many of a province's settlements are main towns. One in ruins counts as what it is: none.
    fn main_towns(&self, table: &Table, lands: &Lands, province: &str) -> usize {
        settlements_of(table, lands, province).iter().filter(|s| self.estates.is_major(&s.main)).count()
    }

    /// What may not be meant of the provinces the tables change: the game's own are as they are.
    pub(crate) fn check_provinces(&self, table: &Table, lands: &Lands, objectives: &[u8]) -> Vec<(String, Option<String>)> {
        let mut changed: BTreeMap<&str, ()> = BTreeMap::new();
        for s in &table.all {
            let (now, game) = (lands.province_of(&s.region), lands.game_province_of(&s.region));
            if now != game {
                changed.extend(now.into_iter().chain(game).map(|p| (p, ())));
            }
        }
        changed.extend(lands.gone().filter_map(|r| lands.game_province_of(r)).map(|p| (p, ())));
        let objectives = String::from_utf8_lossy(objectives);
        let most = lands.most_regions();
        let named = |key: &str| objectives.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == key);
        let mut out = vec![];
        for province in changed.into_keys() {
            let (has, name) = (settlements_of(table, lands, province), lands.province(province));
            let first = has.first().map(|s| s.region.clone());
            if has.is_empty() {
                if named(province) {
                    out.push((format!("{name} has no region left and a victory condition asks for it"), None));
                }
                continue;
            }
            if has.len() > most {
                out.push((format!("{name} has {} regions, more than {most}", has.len()), first.clone()));
            }
            match self.main_towns(table, lands, province) {
                1 => {}
                0 if has.iter().any(|s| self.estates.is_ruin(&s.main)) => {}
                0 => out.push((format!("{name} has no main town: none of its settlements is built as a province's capital"), first)),
                n => out.push((format!("{name} has {n} main towns"), first)),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_provinces_key_is_like_the_games() {
        let lands = Lands::default();
        assert_eq!(new_key(&lands, "att_prov_italia", "Campania Félix & Co"), "att_prov_campania_felix_co");
        assert_eq!(new_key(&lands, "other", "東"), "wce_prov_new");
        let mut t = wce_terrain::campaign_start::CampaignTables::default();
        t.make_province("att_prov_roma", &vec![]);
        assert_eq!(new_key(&lands.with(&t), "att_prov_italia", "Roma"), "att_prov_roma_2");
    }
}
