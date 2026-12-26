//! `weather/weather_definitions.xml`: the one file of the game's weather definitions (the engine loads this path only; docs/re/particles.md,
//! "Weather definition type and ranges"). Its columns as the Weather definitions panel edits them, the names it defines, and the places an
//! environment or lighting file names one (`WEATHER@definition_name`, `WEATHER_DEFINITION_REF@definition_name`), renamed without touching
//! any other byte.

use wce_formats::xml_doc::{XmlDoc, encode_entities};

/// The file's path in the game's files.
pub const PATH: &str = "weather/weather_definitions.xml";

/// The element of a definition.
pub const ELEMENT: &str = "WEATHER_DEFINITION";

/// The definition the game falls back to when an environment names none: never renamed or deleted.
pub const NONE: &str = "none";

/// The elements of an environment or lighting file that name a definition, in `definition_name`. The engine reads only `WEATHER`'s
/// (`weather` in an `<environment_file>`); `WEATHER_DEFINITION_REF` is an older element it has no class for (docs/re/particles.md), renamed
/// too so the files stay consistent.
const REFERRING: [&str; 3] = ["WEATHER", "weather", "WEATHER_DEFINITION_REF"];

/// How a column is edited.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColumnKind {
    /// The definition's name: changed through Rename.
    Name,

    /// One of `TYPES`.
    Type,

    /// A whole number in a range.
    Int { lo: i64, hi: i64 },

    /// A number, in a range when the engine's property list gives one.
    Float { lo: f32, hi: Option<f32> },

    /// The name of a `vfx/<name>.xml` effect, or none.
    Vfx,
}

/// A column of the table: an attribute of `WEATHER_DEFINITION`.
#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub attr: &'static str,

    /// The header (short).
    pub label: &'static str,

    /// The header's tooltip.
    pub tip: &'static str,
    pub kind: ColumnKind,

    /// What the engine takes when the attribute is missing (its constructor's value; docs/re/particles.md, "Wind").
    pub default: f32,
}

const fn col(attr: &'static str, label: &'static str, kind: ColumnKind, default: f32, tip: &'static str) -> Column {
    Column { attr, label, tip, kind, default }
}

/// Every attribute the engine reads, in the order the game's file writes them.
pub const COLUMNS: [Column; 14] = [
    col(
        "name",
        "Name",
        ColumnKind::Name,
        0.0,
        "The name environment and lighting files give in WEATHER@definition_name (exact, case as written). Double-click, or \
         right-click > Rename, to rename it in every file that names it.",
    ),
    col(
        "type",
        "Type",
        ColumnKind::Type,
        0.0,
        "What the shaders are told about the weather (g_weather_type). Rain makes buildings, terrain and trees wet, with rain \
         streaks; none, snow and dust draw the same in every shader. The engine also reads it, with the severity, as the battle's \
         weather condition (light or heavy rain, light or heavy snow, calm or windy; dust counts as none). The falling rain, snow \
         or dust itself is vfx1 / vfx2.",
    ),
    col(
        "severity",
        "Severity",
        ColumnKind::Int { lo: 0, hi: 2 },
        0.0,
        "0 to 2 (the engine's range). The game's files give 0 to light weather, 1 to heavy and 2 to storms. The engine combines it \
         with the type into a weather condition: with rain or snow, 2 is the heavy kind and 0 or 1 the light one; with none or dust, \
         anything above 0 counts as windy. It is also handed to the battle's sound when a battle starts. Nothing draws differently \
         by it.",
    ),
    col(
        "vfx1",
        "VFX 1",
        ColumnKind::Vfx,
        0.0,
        "The effect that falls around the camera (vfx/<name>.xml): the rain, snow, dust or ash. Empty: none.",
    ),
    col(
        "vfx2",
        "VFX 2",
        ColumnKind::Vfx,
        0.0,
        "A second effect played with VFX 1 (vfx/<name>.xml). No definition of the game uses it. Empty: none.",
    ),
    col(
        "wind_size_min",
        "Wind min",
        ColumnKind::Float { lo: 0.0, hi: Some(2.0) },
        0.0,
        "The wind's strength between gusts (0 to 2). The strength moves the vegetation, the effects and the clouds.",
    ),
    col(
        "wind_size_max",
        "Wind max",
        ColumnKind::Float { lo: 0.0, hi: Some(2.0) },
        1.0,
        "The strongest a gust can make the wind (0 to 2): a gust adds up to max - min to the strength.",
    ),
    col(
        "wind_gust_size_variation",
        "Gust size var.",
        ColumnKind::Float { lo: 0.0, hi: Some(1.0) },
        0.5,
        "How much gusts differ in size (0 to 1): a gust adds (1 - v + random x v) x (max - min). 0: every gust reaches max.",
    ),
    col(
        "wind_gust_duration",
        "Gust duration",
        ColumnKind::Float { lo: 0.0, hi: None },
        2.0,
        "How long a gust lasts, in seconds (before its variation).",
    ),
    col(
        "wind_gust_duration_variation",
        "Duration var.",
        ColumnKind::Float { lo: 0.0, hi: Some(1.0) },
        0.5,
        "How much gusts differ in length (0 to 1): a gust lasts (1 - v + random x v) x the duration.",
    ),
    col(
        "wind_gust_interval",
        "Gust interval",
        ColumnKind::Float { lo: 0.0, hi: None },
        3.0,
        "Seconds between the chances of a gust (counted after a gust ends).",
    ),
    col(
        "wind_gust_probability",
        "Gust chance",
        ColumnKind::Float { lo: 0.0, hi: Some(1.0) },
        1.0,
        "The chance that a gust starts at each interval (0 to 1).",
    ),
    col(
        "wind_gust_curve",
        "Gust curve",
        ColumnKind::Float { lo: 0.0, hi: None },
        4.0,
        "The shape of a gust: over it (x from 0 to 1) the strength follows exp(-0.5 ((x - 1) x curve)^2), strongest as the gust \
         ends. Higher: the gust builds up later and more suddenly.",
    ),
    col(
        "wind_vegetation_multiplier",
        "Vegetation",
        ColumnKind::Float { lo: 0.0, hi: Some(1.0) },
        0.0,
        "How much the wind sways trees and grass (0 to 1; the vegetation shaders' wind). 0: they stand still.",
    ),
];

/// The values of `type` the engine takes (its enum `WEATHER_TYPE_NEW`), with what each does.
pub const TYPES: [(&str, &str); 4] = [
    ("WT_NONE", "No weather for the shaders (0)."),
    ("WT_RAIN", "Rain (1): buildings, terrain and trees get wet, with rain streaks."),
    ("WT_SNOW", "Snow (2): drawn as none by every shader; the snow on the ground comes from the battle, the falling snow from the VFX."),
    ("WT_DUST", "Dust (3): drawn as none by every shader; no definition of the game uses it (the desert ones are WT_NONE with dust VFX)."),
];

/// The column of an attribute.
pub fn column(attr: &str) -> Option<&'static Column> {
    COLUMNS.iter().find(|c| c.attr == attr)
}

/// The `WEATHER_DEFINITION` elements, in file order.
pub fn definitions(xml: &XmlDoc) -> Vec<usize> {
    xml.elements().iter().enumerate().filter(|(_, e)| e.name == ELEMENT).map(|(i, _)| i).collect()
}

/// The names defined, in file order.
pub fn names(xml: &XmlDoc) -> Vec<String> {
    definitions(xml).into_iter().filter_map(|e| xml.get(e, "name")).collect()
}

/// The definition of a name (exact).
pub fn find(xml: &XmlDoc, name: &str) -> Option<usize> {
    definitions(xml).into_iter().find(|&e| xml.get(e, "name").as_deref() == Some(name))
}

/// The element that holds the definitions (the group), where a new one goes.
pub fn group(xml: &XmlDoc) -> Option<usize> {
    let first = definitions(xml).into_iter().next();
    first.and_then(|e| xml.elements()[e].parent).or_else(|| xml.roots().first().copied())
}

/// A name not taken yet: `base`, else `base 2`, `base 3`...
pub fn free_name(xml: &XmlDoc, base: &str) -> String {
    let taken = names(xml);
    if !taken.iter().any(|n| n == base) {
        return base.to_owned();
    }

    (2..).map(|k| format!("{base} {k}")).find(|n| !taken.contains(n)).expect("some number is free")
}

/// Why `new` can't be the name of the definition `elem` (`None`: it can).
pub fn name_problem(xml: &XmlDoc, elem: usize, new: &str) -> Option<String> {
    let old = xml.get(elem, "name").unwrap_or_default();
    if old == NONE {
        return Some(format!("'{NONE}' is the definition the game takes when an environment names none: it keeps its name."));
    }

    if new.trim().is_empty() {
        return Some("A definition needs a name.".to_owned());
    }

    if new != new.trim() {
        return Some("The name starts or ends with a space: environments would have to name it so.".to_owned());
    }

    (new != old && find(xml, new).is_some()).then(|| format!("'{new}' is defined already."))
}

/// The places a file names `name` (exact): (element, attribute) of each `definition_name`.
pub fn references(xml: &XmlDoc, name: &str) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for (e, el) in xml.elements().iter().enumerate() {
        if !REFERRING.contains(&el.name.as_str()) {
            continue;
        }

        if let Some(a) = xml.find_attr(e, "definition_name")
            && xml.get(e, "definition_name").as_deref() == Some(name)
        {
            out.push((e, a));
        }
    }

    out
}

/// Every name a file gives, once each, in file order.
pub fn named(xml: &XmlDoc) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (e, el) in xml.elements().iter().enumerate() {
        if REFERRING.contains(&el.name.as_str())
            && let Some(n) = xml.get(e, "definition_name")
            && !out.contains(&n)
        {
            out.push(n);
        }
    }

    out
}

/// True when the file defines `name` itself (the old layout of some .environment files: its own `WEATHER_DEFINITION_GROUP`, which the
/// game ignores).
pub fn defines_itself(xml: &XmlDoc, name: &str) -> bool {
    find(xml, name).is_some()
}

/// Makes every place the file names `old` name `new` (only those bytes change). Returns how many it changed.
pub fn rename_references(xml: &mut XmlDoc, old: &str, new: &str) -> usize {
    let places = references(xml, old);
    for &(e, a) in &places {
        let quote = xml.elements()[e].attrs[a].quote;
        xml.set_attr_raw(e, a, encode_entities(new.as_bytes(), quote));
    }

    places.len()
}

/// The text of a new definition, every attribute the engine reads written with the values of `none` (no wind, no effect).
pub fn new_definition_text(name: &str) -> String {
    let mut s =
        format!("<{ELEMENT} name='{}' type='WT_NONE' severity='0'", String::from_utf8_lossy(&encode_entities(name.as_bytes(), b'\'')));
    for c in COLUMNS.iter().filter(|c| c.attr.starts_with("wind_")) {
        s += &format!(" {}='0'", c.attr);
    }

    s + " />"
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "<WEATHER_DEFINITION_GROUP name='Weather Definitions' >\r\n    <WEATHER_DEFINITION name='none' type='WT_NONE' \
                        severity='0' />\r\n\t<WEATHER_DEFINITION name='rain heavy' type='WT_RAIN' severity='1' vfx1='weather_vfx_rain_heavy' \
                        />\r\n\t</WEATHER_DEFINITION_GROUP>\r\n";

    const ENV: &str = "<ENVIRONMENT>\n<WEATHER definition_name=\"rain heavy\" wind_dir_random='true'/>\n<X>\
                       <WEATHER_DEFINITION_REF name='Weather' definition_name='rain heavy'/></X>\n\
                       <WEATHER_DEFINITION_REF name='Other' definition_name='Rain heavy'/>\n</ENVIRONMENT>\n";

    fn doc(text: &str) -> XmlDoc {
        XmlDoc::parse(text.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn names_and_group() {
        let x = doc(FILE);
        assert_eq!(names(&x), ["none", "rain heavy"]);
        assert_eq!(group(&x), Some(0));
        assert_eq!(free_name(&x, "rain heavy"), "rain heavy 2");
        assert_eq!(free_name(&x, "snow"), "snow");
    }

    #[test]
    fn name_problems() {
        let x = doc(FILE);
        let none = find(&x, "none").unwrap();
        let rain = find(&x, "rain heavy").unwrap();
        assert!(name_problem(&x, none, "nothing").is_some());
        assert!(name_problem(&x, rain, "none").is_some());
        assert!(name_problem(&x, rain, "").is_some());
        assert!(name_problem(&x, rain, " rain").is_some());
        assert!(name_problem(&x, rain, "rain heavy").is_none());
        assert!(name_problem(&x, rain, "downpour").is_none());
    }

    #[test]
    fn rename_changes_only_the_names() {
        let mut x = doc(ENV);
        assert_eq!(named(&x), ["rain heavy", "Rain heavy"]);
        assert_eq!(rename_references(&mut x, "rain heavy", "downpour"), 2);
        let out = String::from_utf8(x.save()).unwrap();
        // Quotes kept, the other case untouched, nothing else changed.
        assert_eq!(
            out,
            ENV.replace("\"rain heavy\"", "\"downpour\"").replace("definition_name='rain heavy'", "definition_name='downpour'")
        );
        assert_eq!(rename_references(&mut x, "nothing", "x"), 0);
    }

    #[test]
    fn an_environment_file_names_definitions() {
        let text = "<environment_file serialise_version=\"11\">\r\n\t<weather definition_name=\"dry breezy\" />\r\n</environment_file>";
        let mut x = doc(text);
        assert_eq!(named(&x), ["dry breezy"]);
        assert_eq!(rename_references(&mut x, "dry breezy", "calm"), 1);
        assert_eq!(x.save(), text.replace("dry breezy", "calm").as_bytes());
    }

    #[test]
    fn new_definition_has_every_attribute() {
        let text = new_definition_text("it's");
        let x = doc(&text);
        let e = definitions(&x)[0];
        assert_eq!(x.get(e, "name").as_deref(), Some("it's"));
        for c in &COLUMNS {
            assert!(c.kind == ColumnKind::Vfx || x.get(e, c.attr).is_some(), "{} missing", c.attr);
        }
    }

    #[test]
    fn untouched_file_saves_byte_for_byte() {
        let x = doc(FILE);
        assert_eq!(x.save(), FILE.as_bytes());
    }
}
