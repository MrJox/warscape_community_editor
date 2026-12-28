//! A db table of the kit's files ([`TableXml`]) as the game's, by rpfm's schema, and back.

use rpfm_lib::files::db::DB;
use rpfm_lib::files::table::DecodedData;
use rpfm_lib::schema::{Definition, Field, FieldType, Schema};
use wce_terrain::table_xml::TableXml;

/// The table of `db`'s rows, its columns by name as the kit has them.
#[must_use]
pub fn from_db(name: &str, db: &DB) -> TableXml {
    let mut columns: Vec<(usize, String)> =
        db.definition().fields_processed().iter().enumerate().map(|(i, f)| (i, f.name().to_owned())).collect();
    columns.sort_by(|a, b| a.1.cmp(&b.1));
    let mut table = TableXml::new(name);
    for row in db.data().iter() {
        let values: Vec<(&str, String)> = columns.iter().map(|(i, c)| (c.as_str(), value_text(&row[*i]))).collect();
        table.push(&values);
    }
    table
}

/// The table as the game's: the columns of the schema's newest definition, an empty or missing value its type's zero.
///
/// # Errors
///
/// The schema does not have the table, or a value is not of its column's type.
pub fn to_db(xml: &TableXml, schema: &Schema) -> Result<DB, String> {
    let table = format!("{}_tables", xml.name());
    to_db_as(xml, newest_definition(schema, &table).ok_or_else(|| format!("the schema has no {table}"))?)
}

/// The table as the game's, with `definition`'s columns.
pub(super) fn to_db_as(xml: &TableXml, definition: &Definition) -> Result<DB, String> {
    let fields = definition.fields_processed();
    let mut rows = Vec::with_capacity(xml.len());
    for i in 0..xml.len() {
        rows.push(fields.iter().map(|f| value(xml, i, f)).collect::<Result<Vec<_>, _>>()?);
    }

    let mut db = DB::new(definition, None, &format!("{}_tables", xml.name()));
    db.set_data(&rows).map_err(|e| format!("{}: {e}", xml.name()))?;
    Ok(db)
}

fn value(xml: &TableXml, row: usize, field: &Field) -> Result<DecodedData, String> {
    // Three columns in the kit, one here, with a name of rpfm's own.
    if *field.field_type() == FieldType::ColourRGB && xml.get(row, field.name()).is_none() {
        let part = |c: &str| xml.get(row, c).and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
        return Ok(DecodedData::ColourRGB(format!("{:02X}{:02X}{:02X}", part("r"), part("g"), part("b"))));
    }
    match xml.get(row, field.name()) {
        Some(v) if !v.is_empty() => DecodedData::new_from_type_and_string(field.field_type(), &v)
            .map_err(|e| format!("{} row {}, {} \"{v}\": {e}", xml.name(), row + 1, field.name())),
        _ => Ok(DecodedData::new_from_type_and_value(field.field_type(), &None)),
    }
}

/// The definition a table without a file of the game's is made with.
pub(super) fn newest_definition<'a>(schema: &'a Schema, table: &str) -> Option<&'a Definition> {
    schema.definitions_by_table_name(table)?.iter().max_by_key(|d| *d.version())
}

/// A value as the kit writes it: `1` and `0` for yes and no, a number with the digits it needs.
fn value_text(value: &DecodedData) -> String {
    match value {
        DecodedData::Boolean(v) => u8::from(*v).to_string(),
        DecodedData::F32(v) => v.to_string(),
        DecodedData::F64(v) => v.to_string(),
        v => v.data_to_string().into_owned(),
    }
}
