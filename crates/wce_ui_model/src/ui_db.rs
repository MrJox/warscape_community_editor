//! What the `.twui.xml` preview reads from the game's DB to evaluate the layouts' contexts as a player would see them: the factions
//! (their names, subcultures and cultures), each campaign's playable factions, the court offices' titles.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use rpfm_lib::schema::Schema;
use wce_vfs::Vfs;
use wce_vfs::db::{Row, table_rows};

use crate::cco::{Scope, Val};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Faction {
    pub key: String,
    pub subculture: String,
}

/// A court office's title for a culture, subculture, faction or campaign.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostTitle {
    pub position: String,
    pub culture: String,
    pub faction: String,
    pub subculture: String,
    pub campaign: String,
    pub title: String,
}

/// The tables the preview reads.
#[derive(Clone, Debug, Default)]
pub struct UiDb {
    pub factions: Vec<Faction>,
    /// Subculture -> culture.
    pub cultures: HashMap<String, String>,
    /// The campaigns, the main one first, and each one's playable factions.
    pub campaigns: Vec<String>,
    pub campaign_factions: HashMap<String, Vec<String>>,
    pub posts: Vec<PostTitle>,
    /// The effect bundles and effects.
    pub effects: Rc<crate::effects::EffectDb>,
}

/// The player the preview is drawn for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Perspective {
    pub campaign: String,
    pub faction: String,
    pub culture: String,
    pub subculture: String,
}

fn col(row: &Row, k: &str) -> String {
    row.get(k).cloned().unwrap_or_default()
}

impl UiDb {
    /// The tables from the mounted packs, through rpfm's schema of the game.
    pub fn load(vfs: &Vfs, schema_path: &Path, loc: &HashMap<String, String>) -> Self {
        let Ok(schema) = Schema::load(schema_path, None) else { return Self::default() };
        let mut db = UiDb::default();
        for r in table_rows(&schema, vfs, "factions_tables") {
            let key = col(&r, "key");
            if !key.is_empty() {
                db.factions.push(Faction { key, subculture: col(&r, "subculture") });
            }
        }

        // Several files may have a row of one key (a mod's and the game's): the one whose name sorts first counts, as in the game. The rows
        // come in that order, and the sort keeps it.
        db.factions.sort_by(|a, b| a.key.cmp(&b.key));
        db.factions.dedup_by(|later, first| later.key == first.key);
        for r in table_rows(&schema, vfs, "cultures_subcultures_tables") {
            db.cultures.entry(col(&r, "subculture")).or_insert_with(|| col(&r, "culture"));
        }

        for r in table_rows(&schema, vfs, "frontend_faction_to_frontend_faction_leaders_tables") {
            let (c, f) = (col(&r, "campaign_key"), col(&r, "frontend_faction"));
            if c.is_empty() || f.is_empty() {
                continue;
            }

            let list = db.campaign_factions.entry(c).or_default();
            if !list.contains(&f) {
                list.push(f);
            }
        }

        db.campaigns = db.campaign_factions.keys().cloned().collect();
        db.campaigns.sort();
        if let Some(i) = db.campaigns.iter().position(|c| c.contains("_main_")) {
            let main = db.campaigns.remove(i);
            db.campaigns.insert(0, main);
        }

        let junctions = table_rows(&schema, vfs, "effect_bundles_to_effects_junctions_tables");
        let effects = table_rows(&schema, vfs, "effects_tables");
        db.effects = Rc::new(crate::effects::EffectDb::from_rows(&junctions, &effects, loc));
        for r in table_rows(&schema, vfs, "ministerial_positions_culture_details_tables") {
            let title = loc
                .get(&format!("ministerial_positions_strings_on_screen_{}", col(&r, "localised_string_key")))
                .cloned()
                .unwrap_or_default();
            db.posts.push(PostTitle {
                position: col(&r, "ministerial_position_key"),
                culture: col(&r, "culture_key"),
                faction: col(&r, "faction_key"),
                subculture: col(&r, "subculture_key"),
                campaign: col(&r, "campaign_key"),
                title,
            });
        }

        db
    }

    /// The perspective of a faction (its subculture and culture from the tables).
    pub fn perspective(&self, campaign: &str, faction: &str) -> Perspective {
        let subculture = self.factions.iter().find(|f| f.key == faction).map(|f| f.subculture.clone()).unwrap_or_default();
        let culture = self.cultures.get(&subculture).cloned().unwrap_or_default();
        Perspective { campaign: campaign.to_owned(), faction: faction.to_owned(), culture, subculture }
    }

    /// The first campaign and its first playable faction.
    pub fn default_perspective(&self) -> Perspective {
        let campaign = self.campaigns.first().cloned().unwrap_or_default();
        let faction = self
            .campaign_factions
            .get(&campaign)
            .and_then(|f| f.first().cloned())
            .or_else(|| self.factions.first().map(|f| f.key.clone()))
            .unwrap_or_default();
        self.perspective(&campaign, &faction)
    }

    /// A court office's title for the perspective: its own faction's row first (another faction's is penalised), then its subculture's,
    /// its culture's, and the rows of no campaign or its campaign; `{{tr:k}}` in the title resolved.
    pub fn post_title(&self, position: &str, p: &Perspective, loc: &HashMap<String, String>) -> Option<String> {
        let score = |t: &PostTitle| {
            let mut s = 0;
            if !t.faction.is_empty() {
                s += if !p.faction.is_empty() && t.faction == p.faction { 100 } else { -50 };
            }

            if !p.subculture.is_empty() && t.subculture == p.subculture {
                s += 20;
            }

            if !p.culture.is_empty() && t.culture == p.culture {
                s += 10;
            }

            if t.campaign.is_empty() || (!p.campaign.is_empty() && t.campaign == p.campaign) {
                s += 5;
            }

            s
        };
        // The first of the best scores, as a stable sort would give.
        let mut best: Option<&PostTitle> = None;
        for t in self.posts.iter().filter(|t| t.position == position && !t.title.is_empty()) {
            if best.is_none_or(|b| score(t) > score(b)) {
                best = Some(t);
            }
        }

        let title = best?.title.clone();
        Some(crate::loc::resolve_text(&title, loc))
    }

    /// The root scope's contexts for a perspective: `PlayersFaction` (`Name`, `Key`, its subculture, culture and faction records), the
    /// campaign's key, and the records under their own names, as a layout of the player's faction or characters has them. Another faction's
    /// (`FactionContext.FactionRecordContext.Key`) is not known, nor is what the perspective has no key of.
    pub fn players_scope(&self, p: &Perspective, loc: &HashMap<String, String>) -> Scope {
        let known = |fields: &[(&str, &str)]| -> Vec<(String, Val)> {
            fields.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| ((*k).to_owned(), Val::str(*v))).collect()
        };
        let record = |name: &str, key: &str| (name.to_owned(), Val::Map(Rc::new(known(&[("Key", key)]))));
        let records = [
            record("SubcultureRecordContext", &p.subculture),
            record("CultureRecordContext", &p.culture),
            record("FactionRecordContext", &p.faction),
        ];
        let name = loc.get(&format!("factions_screen_name_{}", p.faction)).unwrap_or(&p.faction);
        let mut faction = known(&[("Name", name.as_str()), ("Key", p.faction.as_str())]);
        faction.extend(records.iter().cloned());

        let campaign = known(&[("CurrentCampaignKey", p.campaign.as_str())]);
        let mut vars = HashMap::from(records);
        vars.extend(campaign.iter().cloned());
        vars.insert("PlayersFaction".to_owned(), Val::Map(Rc::new(faction)));
        vars.insert("CampaignRoot".to_owned(), Val::Map(Rc::new(campaign)));
        Scope { vars: Rc::new(vars), effects: Some(self.effects.clone()), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> UiDb {
        let post = |position: &str, faction: &str, subculture: &str, title: &str| PostTitle {
            position: position.into(),
            faction: faction.into(),
            subculture: subculture.into(),
            title: title.into(),
            ..Default::default()
        };
        UiDb {
            factions: vec![Faction { key: "3k_main_faction_cao_cao".into(), subculture: "3k_main_chinese".into() }],
            cultures: HashMap::from([("3k_main_chinese".into(), "3k_main_chinese".into())]),
            campaigns: vec!["3k_main_campaign_map".into()],
            campaign_factions: HashMap::from([("3k_main_campaign_map".into(), vec!["3k_main_faction_cao_cao".into()])]),
            posts: vec![
                post("pm", "", "", "Chancellor"),
                post("pm", "3k_main_faction_sun_jian", "", "Sun's Chancellor"),
                post("pm", "", "3k_main_chinese", "{{tr:pm}}"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn perspective_and_titles() {
        let db = db();
        let p = db.default_perspective();
        assert_eq!(
            p,
            Perspective {
                campaign: "3k_main_campaign_map".into(),
                faction: "3k_main_faction_cao_cao".into(),
                culture: "3k_main_chinese".into(),
                subculture: "3k_main_chinese".into()
            }
        );
        let loc = HashMap::from([("ui_text_replacements_localised_text_pm".to_owned(), "Grand Chancellor".to_owned())]);
        assert_eq!(
            db.post_title("pm", &p, &loc).as_deref(),
            Some("Grand Chancellor"),
            "the subculture's row wins, another faction's loses"
        );
        let s = db.players_scope(&p, &HashMap::from([("factions_screen_name_3k_main_faction_cao_cao".to_owned(), "Cao Cao".to_owned())]));
        assert_eq!(crate::cco::eval_expr("ToUpper(PlayersFaction.Name)", &s, None), Some(Val::str("CAO CAO")));
    }

    #[test]
    fn perspective_gates() {
        let db = db();
        let shown = |p: &Perspective, id: &str, f: &str| {
            let cb = crate::cco::Callback { id: id.into(), func: Some(f.into()), ..Default::default() };
            crate::cco::script_visibility(&[cb], None, &db.players_scope(p, &HashMap::new()))
        };
        let p = db.default_perspective();
        for (id, f, want) in [
            ("ContextVisibilitySetter", r#"SubcultureRecordContext.Key == "3k_dlc06_subculture_nanman""#, Some(false)),
            ("ContextVisibilitySetter", r#"SubcultureRecordContext.Key == "3k_main_chinese""#, Some(true)),
            (
                "ContextVisibilitySetter",
                r#"PlayersFaction.SubcultureRecordContext.Key == "3k_dlc06_subculture_nanman" && Any"#,
                Some(false),
            ),
            ("ContextVisibilitySetter", r#"CampaignRoot.CurrentCampaignKey == "3k_dlc04_start_pos""#, Some(false)),
            ("ContextVisibilitySetter", r#"A == "x" || SubcultureRecordContext.Key == "y""#, None),
            ("ContextTrashOnCondition", r#"FactionRecordContext.Key != "3k_main_faction_yuan_shao""#, Some(false)),
            ("ContextTrashOnCondition", r#"FactionRecordContext.Key != "3k_main_faction_yuan_shao" && Any"#, None),
            // The faction of a row's character, not the player's.
            ("ContextTrashOnCondition", r#"FactionContext.FactionRecordContext.Key != "3k_dlc04_faction_empress_he""#, None),
            // CA switches a callback off by its name.
            ("#ContextVisibilitySetter", r#"CurrentCampaignKey == "3k_dlc04_start_pos""#, None),
        ] {
            assert_eq!(shown(&p, id, f), want, "{id}: {f}");
        }

        // Without the tables no key is known, so nothing is decided by one.
        let none = Perspective::default();
        assert_eq!(shown(&none, "ContextVisibilitySetter", r#"PlayersFaction.Key == "x""#), None);
        assert_eq!(shown(&none, "ContextVisibilitySetter", r#"CurrentCampaignKey == "x""#), None);
    }
}
