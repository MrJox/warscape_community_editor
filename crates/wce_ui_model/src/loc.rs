//! The game's localised strings: every `text/**/*.loc` of the mounted packs (rpfm decodes them), key -> text. A `.twui.xml` layout
//! names the text of a state by its `textlabel` (`uied_component_texts_localised_string_<label>`), and a text another one by `{{tr:key}}`
//! (`ui_text_replacements_localised_text_<key>`).

use std::collections::HashMap;
use std::io::Cursor;

use rpfm_lib::files::loc::Loc;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_vfs::Vfs;

/// Loc key prefix of a layout's localised state text.
pub const UIED_TEXT: &str = "uied_component_texts_localised_string_";

/// Loc key prefix of a `{{tr:key}}` replacement.
pub const TEXT_REPLACEMENT: &str = "ui_text_replacements_localised_text_";

/// Every loc string of the mounted packs. Of files with one key the one whose name sorts first counts, whatever pack it is in, as in the
/// game.
pub fn load_loc(vfs: &Vfs) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for path in vfs.list("text/", ".loc") {
        let Ok(bytes) = vfs.read(path) else { continue };
        let Ok(loc) = Loc::decode(&mut Cursor::new(&bytes), &Some(DecodeableExtraData::default())) else { continue };
        for row in loc.data().iter() {
            if let (Some(k), Some(v)) = (row.first(), row.get(1)) {
                out.entry(k.data_to_string().into_owned()).or_insert_with(|| v.data_to_string().into_owned());
            }
        }
    }

    out
}

/// A loc text ready to show, short of markup: `{{tr:key}}` replacements expanded (an unknown one kept), escaped `\n` line breaks made
/// real.
pub fn resolve_text(s: &str, loc: &HashMap<String, String>) -> String {
    normalise_newlines(&expand_replacements(s, loc, 0))
}

fn expand_replacements(s: &str, loc: &HashMap<String, String>, depth: u32) -> String {
    if depth > 8 || !s.contains("{{tr:") {
        return s.to_owned();
    }

    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("{{tr:") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 5..];
        match after.find("}}") {
            Some(j) => {
                let key = after[..j].trim();
                match loc.get(&format!("{TEXT_REPLACEMENT}{key}")) {
                    Some(v) => out.push_str(&expand_replacements(v, loc, depth + 1)),
                    None => out.push_str(&rest[i..i + 5 + j + 2]),
                }

                rest = &after[j + 2..];
            }

            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }

    out.push_str(rest);
    out
}

/// Loc text stores line breaks as escaped `\n` (one or more backslashes).
fn normalise_newlines(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            let mut j = i;
            while j < b.len() && b[j] == b'\\' {
                j += 1;
            }

            if j < b.len() && b[j] == b'n' {
                out.push('\n');
                i = j + 1;
                continue;
            }

            out.push_str(&s[i..j]);
            i = j;
            continue;
        }

        let ch = s[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Text without its `[[...]]` markup tags (colours, bold, images), for drawing it plain.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("[[") {
        out.push_str(&rest[..i]);
        match rest[i..].find("]]") {
            Some(j) => rest = &rest[i + j + 2..],
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }

    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacements_newlines_and_markup() {
        let loc = HashMap::from([
            (format!("{TEXT_REPLACEMENT}gold"), "[[col:yellow]]Gold[[/col]]".to_owned()),
            (format!("{TEXT_REPLACEMENT}a"), "{{tr:gold}}!".to_owned()),
        ]);
        assert_eq!(resolve_text("Pay {{tr:a}} {{tr:nope}}", &loc), "Pay [[col:yellow]]Gold[[/col]]! {{tr:nope}}");
        assert_eq!(resolve_text(r"one\ntwo\\nthree", &loc), "one\ntwo\nthree");
        assert_eq!(strip_markup("[[col:yellow]]Gold[[/col]] coins [[img:icon]][[/img]]"), "Gold coins ");
    }
}
