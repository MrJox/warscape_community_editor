//! Effect bundles from the DB, for `EffectBundleFromKey(...)` and the `CcoEffectBundle` / `CcoEffect` records the layouts bind: a
//! bundle's title and description, and its effects (`EffectList`) with their icons, priorities, categories and formatted text.

use std::collections::HashMap;
use std::rc::Rc;

use crate::cco::Val;

/// The loc key prefix of a record property, by context object type: a `ContextTextLabel` bound to one of these records shows the
/// `text/db` string `<prefix><record key>`.
pub const RECORD_LOC: &[(&str, &[(&str, &str)])] = &[
    ("CcoEffectBundle", &[("Name", "effect_bundles_localised_title_"), ("Description", "effect_bundles_localised_description_")]),
    ("CcoCampaignPooledResource", &[("Name", "pooled_resources_display_name_")]),
    ("CcoEquippedSetCeo", &[("Title", "ceo_equipped_set_bonuses_title_"), ("Description", "ceo_equipped_set_bonuses_description_")]),
    ("CcoEffect", &[("LocalisedDescriptionWithoutScope", "effects_description_"), ("Description", "effects_description_")]),
];

/// The record properties of a context object type and their loc prefixes.
pub fn record_loc(object_id: &str) -> Option<&'static [(&'static str, &'static str)]> {
    RECORD_LOC.iter().find(|(o, _)| *o == object_id).map(|(_, p)| *p)
}

/// The loc prefixes the effect records read.
const TEXT_PREFIXES: &[&str] = &[
    "effect_bundles_localised_title_",
    "effect_bundles_localised_description_",
    "effects_description_",
    "campaign_effect_scopes_localised_text_",
];

/// One effect of a bundle (`effect_bundles_to_effects_junctions`).
#[derive(Clone, Debug, PartialEq)]
pub struct BundleEffect {
    pub effect: String,
    pub scope: String,
    pub value: f64,
}

/// An effect's display data (`effects_tables`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectInfo {
    pub icon: String,
    pub priority: i64,
    pub category: String,
    /// `icon_supplement_colour_type`: `positive_value_is_good`, `negative_value_is_good`, ...
    pub good: String,
}

#[derive(Clone, Debug, Default)]
pub struct EffectDb {
    /// Bundle key -> its effects, in table order.
    pub bundles: HashMap<String, Vec<BundleEffect>>,
    pub effects: HashMap<String, EffectInfo>,
    /// The loc strings the records read (bundle titles and descriptions, effect descriptions, effect scopes).
    pub text: HashMap<String, String>,
}

/// `%+n` / `%n` in an effect's description: its value (a whole number bare).
pub fn format_effect_text(text: &str, value: f64) -> String {
    let n = if value.fract() == 0.0 { format!("{value}") } else { format!("{}", (value * 100.0).round() / 100.0) };
    let signed = if value > 0.0 { format!("+{n}") } else { n.clone() };
    text.replace("%+n", &signed).replace("%n", &n)
}

impl EffectDb {
    /// The tables' rows (column name -> text), in the order of the files' names: of rows with one key the first stands, as in the game.
    pub fn from_rows(junctions: &[HashMap<String, String>], effects: &[HashMap<String, String>], loc: &HashMap<String, String>) -> Self {
        let col = |r: &HashMap<String, String>, k: &str| r.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
        let mut db = EffectDb::default();
        for r in junctions {
            let (bundle, effect, scope) = (col(r, "effect_bundle_key"), col(r, "effect_key"), col(r, "effect_scope"));
            if bundle.is_empty() || effect.is_empty() {
                continue;
            }

            let value = col(r, "value").parse::<f64>().unwrap_or(0.0);
            let list = db.bundles.entry(bundle).or_default();
            if !list.iter().any(|x| x.effect == effect && x.scope == scope) {
                list.push(BundleEffect { effect, scope, value });
            }
        }

        for r in effects {
            let key = col(r, "effect");
            if key.is_empty() {
                continue;
            }

            let info = EffectInfo {
                icon: col(r, "icon").replace('\\', "/"),
                priority: col(r, "priority").parse().unwrap_or(0),
                category: col(r, "category"),
                good: col(r, "icon_supplement_colour_type"),
            };
            db.effects.entry(key).or_insert(info);
        }

        db.text = loc.iter().filter(|(k, _)| TEXT_PREFIXES.iter().any(|p| k.starts_with(p))).map(|(k, v)| (k.clone(), v.clone())).collect();
        db
    }

    fn loc(&self, key: &str) -> Option<&String> {
        self.text.get(key)
    }

    /// A bundle's effects as `CcoEffect` records, in the game's order (ascending priority); None for a bundle the tables don't have.
    pub fn effect_rows(&self, bundle: &str) -> Option<Vec<Val>> {
        let list = self.bundles.get(bundle)?;
        let mut rows: Vec<(i64, Val)> = list
            .iter()
            .map(|e| {
                let info = self.effects.get(&e.effect).cloned().unwrap_or_default();
                let text = self
                    .loc(&format!("effects_description_{}", e.effect))
                    .map_or_else(|| e.effect.clone(), |t| format_effect_text(t, e.value));
                let scoped = match self.loc(&format!("campaign_effect_scopes_localised_text_{}", e.scope)) {
                    Some(s) if !s.is_empty() => format!("{text} {s}"),
                    _ => text.clone(),
                };
                let positive = match info.good.as_str() {
                    "negative_value_is_good" => e.value < 0.0,
                    "" | "positive_value_is_good" => e.value > 0.0,
                    _ => true,
                };
                let icon = if info.icon.is_empty() { String::new() } else { format!("ui/campaign ui/effect_bundles/{}", info.icon) };
                let row = Val::map(vec![
                    ("__effect", Val::Bool(true)),
                    ("Key", Val::str(e.effect.clone())),
                    ("Value", Val::Num(e.value)),
                    ("Priority", Val::Num(info.priority as f64)),
                    ("Category", Val::Str(info.category.clone())),
                    ("IconPath", Val::Str(icon)),
                    ("LocalisedDescriptionWithoutScope", Val::Str(text.clone())),
                    ("LocalisedDescription", Val::Str(scoped)),
                    ("Description", Val::Str(text)),
                    ("IsPositive", Val::Bool(positive)),
                ]);
                (info.priority, row)
            })
            .collect();
        rows.sort_by_key(|(p, _)| *p);
        Some(rows.into_iter().map(|(_, r)| r).collect())
    }

    /// `EffectBundleFromKey(key)`: the bundle's `Key`, `Name` and `Description` (Nil when the loc has none), and its `EffectList` when the
    /// tables have it. Strings missing from the DB's own text are read from `loc`.
    pub fn bundle_record(this: Option<&Self>, key: &str, loc: Option<&HashMap<String, String>>) -> Val {
        let text = |k: String| this.and_then(|d| d.loc(&k)).or_else(|| loc.and_then(|l| l.get(&k))).cloned().map_or(Val::Nil, Val::Str);
        let mut fields = vec![
            ("Key", Val::str(key)),
            ("Name", text(format!("effect_bundles_localised_title_{key}"))),
            ("Description", text(format!("effect_bundles_localised_description_{key}"))),
        ];
        if let Some(rows) = this.and_then(|d| d.effect_rows(key)) {
            fields.push(("EffectList", Val::List(Rc::new(rows))));
        }

        Val::map(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kv: &[(&str, &str)]) -> HashMap<String, String> {
        kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn bundles() {
        let junctions = [
            row(&[("effect_bundle_key", "b1"), ("effect_key", "e_late"), ("effect_scope", "s"), ("value", "-2")]),
            row(&[("effect_bundle_key", "b1"), ("effect_key", "e_first"), ("effect_scope", "s"), ("value", "7.5")]),
            row(&[("effect_bundle_key", "b1"), ("effect_key", "e_first"), ("effect_scope", "s"), ("value", "5")]),
        ];
        let effects = [
            row(&[
                ("effect", "e_first"),
                ("icon", "a\\b.png"),
                ("priority", "1"),
                ("category", "info"),
                ("icon_supplement_colour_type", "positive_value_is_good"),
            ]),
            row(&[("effect", "e_late"), ("priority", "9"), ("icon_supplement_colour_type", "negative_value_is_good")]),
        ];
        let loc: HashMap<String, String> = [
            ("effect_bundles_localised_title_b1", "Bundle One"),
            ("effects_description_e_first", "Income: %+n"),
            ("effects_description_e_late", "Upkeep %n%"),
            ("campaign_effect_scopes_localised_text_s", "(faction-wide)"),
            ("unrelated", "x"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let db = EffectDb::from_rows(&junctions, &effects, &loc);
        assert!(!db.text.contains_key("unrelated"));

        let rec = EffectDb::bundle_record(Some(&db), "b1", None);
        assert_eq!(rec.get("Name"), Some(&Val::str("Bundle One")));
        assert_eq!(rec.get("Description"), Some(&Val::Nil));
        let Some(Val::List(rows)) = rec.get("EffectList") else { panic!("no effects") };
        assert_eq!(rows.len(), 2, "the first row of an effect stands");
        assert_eq!(rows[0].get("Description"), Some(&Val::str("Income: +7.5")));
        assert_eq!(rows[0].get("LocalisedDescription"), Some(&Val::str("Income: +7.5 (faction-wide)")));
        assert_eq!(rows[0].get("IconPath"), Some(&Val::str("ui/campaign ui/effect_bundles/a/b.png")));
        assert_eq!(rows[1].get("Description"), Some(&Val::str("Upkeep -2%")));
        assert_eq!(rows[1].get("IsPositive"), Some(&Val::Bool(true)));
        assert!(EffectDb::bundle_record(Some(&db), "unknown", None).get("EffectList").is_none());
    }
}
