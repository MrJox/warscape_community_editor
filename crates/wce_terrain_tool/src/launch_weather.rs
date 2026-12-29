//! The weather a map's battle is launched in: the file chosen, else a summer, dry day in the climate where it is fought. The battle XML has to name the file:
//! without an `<environment_key>` Attila crashes while loading (docs/re/battle_xml.md).

use std::collections::BTreeMap;
use std::io::Cursor;

use rpfm_lib::files::{Decodeable, asset_variation_db::AssetVariationDb};
use wce_launch::TileWeather;
use wce_vfs::files::Files;

const DATABASE: &str = "warscape_asset_variation_db/warscape_asset_variation_db.bin";

/// What the game asks its variation database for (docs/re/variation_db.md, "What the engine asks for"), the climate apart.
const BATTLE: [(&str, &str); 7] = [
    ("battle_type", "land"),
    ("time_of_day", "day"),
    ("precipitation", "dry"),
    ("map", "default_map"),
    ("season", "su"),
    ("climate_change_index", "cc0"),
    ("snow_attrition", "snow_attrition_off"),
];

/// The first of the files (by name) that the game could light a battle in `climate` with, by its database; for a game without one
/// (Rome 2), by the climate's weather folder. None when the packs have no such file.
pub(crate) fn weather(files: &dyn Files, climate: &str) -> Option<String> {
    let first = |mut v: Vec<String>| {
        v.sort();
        v.into_iter().find(|f| files.exists(f))
    };

    if let Ok(bytes) = files.read(DATABASE)
        && let Ok(db) = AssetVariationDb::decode(&mut Cursor::new(bytes), &None)
    {
        return from_database(&db, climate).into_iter().find_map(first);
    }

    [climate, "default", "rome_med"].iter().find_map(|c| {
        let all = files.list(&format!("weather/{}/", c.to_lowercase()), ".environment");
        first(all.into_iter().filter(|f| f.contains("/land/day/dry/")).collect())
    })
}

/// A weather file with what it is for by the packs' database: of the season, the time of day and the precipitation it lights, summer, day
/// and dry where they are among them, else its first.
pub(crate) fn described(files: &dyn Files, file: &str) -> TileWeather {
    let db = files.read(DATABASE).ok().and_then(|b| AssetVariationDb::decode(&mut Cursor::new(b), &None).ok());
    TileWeather { file: file.to_owned(), query: query_of(db.as_ref(), file) }
}

fn query_of(db: Option<&AssetVariationDb>, file: &str) -> BTreeMap<String, String> {
    let all = db.map(|db| db.matches("environment", &BTreeMap::new()).variations);
    let own = all.and_then(|v| v.into_iter().find(|v| wce_vfs::normalize(v.filename()) == wce_vfs::normalize(file)));
    let allowed = db.zip(own).map(|(db, v)| db.allowed_values(*v.flags())).unwrap_or_default();
    let value = |&(category, usual): &(&str, &str)| {
        let of = allowed.iter().find(|(c, _)| *c == category).map_or(&[][..], |(_, v)| v);
        let known = of.iter().any(|v| v.eq_ignore_ascii_case(usual));
        let v = if known { usual } else { of.first().copied().unwrap_or(usual) };
        (category.to_owned(), v.to_lowercase())
    };
    [("season", "su"), ("time_of_day", "day"), ("precipitation", "dry")].iter().map(value).collect()
}

/// The database's files for a battle in `climate`, then, for a climate or a value a mod's database lacks, those of looser questions.
fn from_database(db: &AssetVariationDb, climate: &str) -> Vec<Vec<String>> {
    let known = |category: &str, value: &str| -> Option<String> {
        // The kit's list names one category otherwise (`battle_types`); the answers go by the values alone.
        let c = db.category(category).or_else(|| db.category(&format!("{category}s")))?;
        c.values().iter().find(|v| v.eq_ignore_ascii_case(value)).cloned()
    };

    let ask = |pairs: &[(&str, &str)]| -> Vec<String> {
        let query = pairs.iter().filter_map(|&(c, v)| Some((c.to_owned(), known(c, v)?))).collect();
        db.matches("environment", &query).variations.iter().map(|v| wce_vfs::normalize(v.filename())).collect()
    };

    let here = known("climate", climate).unwrap_or_else(|| "default".to_owned());
    let with = |c: &'static [(&'static str, &'static str)]| {
        let mut pairs = c.to_vec();
        pairs.push(("climate", here.as_str()));
        ask(&pairs)
    };

    vec![with(&BATTLE), with(&BATTLE[..3]), ask(&BATTLE[..3])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> AssetVariationDb {
        let file = |name: &str, climate: &str, season: &str, time: &str| {
            format!(
                "<environment_file serialise_version='1' filename='weather\\{name}.environment' map='default_map' climate='{climate}' \
                 season='{season}' climate_change_index='cc0' precipitation='dry' time_of_day='{time}' battle_types='land' \
                 snow_attrition='snow_attrition_off'/>"
            )
        };
        let xml = [
            file("Med_Day", "ROME_Med", "su", "day"),
            file("med_night", "ROME_Med", "su", "night"),
            file("med_winter", "ROME_Med", "wi", "day"),
            file("destruct_winter", "ROME_Destruct", "wi", "day"),
            file("any", "default", "su", "day"),
        ];
        AssetVariationDb::from_environment_map(&format!(
            "<environments serialise_version='1'><environment_files>{}</environment_files></environments>",
            xml.concat()
        ))
        .expect("a database")
    }

    fn first(climate: &str) -> Option<String> {
        from_database(&database(), climate).into_iter().flatten().next()
    }

    #[test]
    fn the_climates_summer_day() {
        assert_eq!(first("rome_med").as_deref(), Some("weather/med_day.environment"));
    }

    #[test]
    fn a_climate_without_a_summer_takes_what_it_has() {
        assert_eq!(first("ROME_Destruct").as_deref(), Some("weather/destruct_winter.environment"));
    }

    #[test]
    fn a_files_own_season_and_time() {
        let of = |f: &str| {
            let q = query_of(Some(&database()), f);
            (q["season"].clone(), q["time_of_day"].clone(), q["precipitation"].clone())
        };
        let is = |s: &str, t: &str| (s.to_owned(), t.to_owned(), "dry".to_owned());
        assert_eq!(of("weather/med_night.environment"), is("su", "night"));
        assert_eq!(of("weather/med_winter.environment"), is("wi", "day"));
        assert_eq!(of("weather/in_no_database.environment"), is("su", "day"));
    }

    #[test]
    fn an_unknown_climate_takes_the_default_ones() {
        assert_eq!(first("mordor").as_deref(), Some("weather/any.environment"));
        assert_eq!(first("").as_deref(), Some("weather/any.environment"));
    }
}
