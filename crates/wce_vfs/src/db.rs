//! The game's DB tables and localisation as plain text, through rpfm's decoders and the game's schema: every file of a table as rows by
//! column name, and the localised texts whose keys start with a prefix (`land_units_onscreen_name_`).

use std::collections::HashMap;
use std::io::Cursor;

use rpfm_lib::files::db::DB;
use rpfm_lib::files::loc::Loc;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use rpfm_lib::schema::Schema;

use crate::files::Files;

/// A DB row, by column name.
pub type Row = HashMap<String, String>;

/// A DB table's rows (every file of `db/<table>/`).
pub fn table_rows(schema: &Schema, files: &dyn Files, table: &str) -> Vec<Row> {
    let mut out = vec![];
    for path in files.list(&format!("db/{table}/"), "") {
        let Ok(bytes) = files.read(&path) else { continue };
        out.extend(rows_of(schema, table, &bytes));
    }

    out
}

/// The rows of one table file.
pub fn rows_of(schema: &Schema, table: &str, bytes: &[u8]) -> Vec<Row> {
    let Some(db) = decode_table(schema, table, bytes) else { return vec![] };
    let names: Vec<String> = db.definition().fields_processed().iter().map(|f| f.name().to_owned()).collect();
    db.data().iter().map(|row| names.iter().cloned().zip(row.iter().map(|c| c.data_to_string().into_owned())).collect()).collect()
}

/// One table file, decoded.
pub fn decode_table(schema: &Schema, table: &str, bytes: &[u8]) -> Option<DB> {
    let mut extra = DecodeableExtraData::default();
    extra.set_schema(Some(schema));
    extra.set_table_name(Some(table));
    DB::decode(&mut Cursor::new(bytes), &Some(extra)).ok()
}

/// The texts of every `text/*.loc` (a game ships them in one file or one a table) whose keys start with one of `prefixes`, by prefix
/// and the rest of the key.
pub fn loc_texts(files: &dyn Files, prefixes: &[&str]) -> HashMap<String, HashMap<String, String>> {
    let mut out: HashMap<String, HashMap<String, String>> = prefixes.iter().map(|p| ((*p).to_owned(), HashMap::new())).collect();
    for path in files.list("text/", ".loc") {
        let Ok(bytes) = files.read(&path) else { continue };
        let Ok(loc) = Loc::decode(&mut Cursor::new(&bytes), &Some(DecodeableExtraData::default())) else { continue };
        for row in loc.data().iter() {
            let (Some(k), Some(v)) = (row.first(), row.get(1)) else { continue };
            let k = k.data_to_string();
            if let Some(p) = prefixes.iter().find(|p| k.starts_with(**p))
                && let Some(texts) = out.get_mut(*p)
            {
                texts.insert(k[p.len()..].to_owned(), v.data_to_string().into_owned());
            }
        }
    }

    out
}
