//! A db table as the Assembly Kit writes it: `raw_data/db/<table>.xml` and `EmpireDesignData/campaigns/<campaign>/<table>.xml`.
//!
//! A `dataroot` with one flat element a row, named as the table, and one element a column in it. Lossless: a table is kept as the text
//! of its rows, so a read and a write are byte-identical, and an edit changes that value's text alone. The kit's own columns that the
//! game's table does not have (a faction's `description`) stay.

use std::sync::{Arc, OnceLock};

use wce_formats::xml_doc::{XmlDoc, decode_entities};

/// A table's text: what is before its first row, its rows (each up to the next one) and what is after the last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableXml {
    name: String,
    head: String,
    rows: Vec<Arc<Row>>,
    tail: String,
}

/// A row's text, and where its columns are in it, looked for once: the tables that share the row share that too, so that after an edit only
/// the rows it changed are read again.
#[derive(Clone, Debug)]
struct Row {
    text: Arc<str>,
    columns: OnceLock<Vec<Column>>,
}

/// The spans of a column's name and of its value.
type Column = ((u32, u32), (u32, u32));

impl PartialEq for Row {
    fn eq(&self, o: &Self) -> bool {
        self.text == o.text
    }
}

impl Eq for Row {}

impl Row {
    fn new(text: Arc<str>) -> Arc<Self> {
        Arc::new(Self { text, columns: OnceLock::new() })
    }

    /// The span of a column's value (its name's case aside). A column without one (`<a/>`) has none.
    fn value_span(&self, column: &str) -> Option<(usize, usize)> {
        let named = |c: &&Column| self.text[c.0.0 as usize..c.0.1 as usize].eq_ignore_ascii_case(column);
        self.columns.get_or_init(|| columns(&self.text)).iter().find(named).map(|c| (c.1.0 as usize, c.1.1 as usize))
    }
}

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<dataroot>\r\n";
const TAIL: &str = "</dataroot>\r\n";

impl TableXml {
    /// A table without rows. `name` is the game's, without `_tables`.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), head: HEAD.to_owned(), rows: vec![], tail: TAIL.to_owned() }
    }

    /// Reads the file of table `name`.
    ///
    /// # Errors
    ///
    /// It is not UTF-8 text or not XML, or something else is among its rows.
    pub fn parse(name: &str, bytes: Vec<u8>) -> Result<Self, String> {
        let error = |e: &dyn std::fmt::Display| format!("{name}.xml: {e}");
        let text = String::from_utf8(bytes).map_err(|e| error(&e))?;
        let doc = XmlDoc::parse(text.clone().into_bytes()).map_err(|e| error(&e))?;
        // The document's text is the file's but for a byte order mark.
        let shift = text.len() - doc.original_text().len();
        let starts: Vec<usize> = doc.elements_named(name).iter().map(|&i| doc.elements()[i].start_off + shift).collect();
        let Some((&first, &last)) = starts.first().zip(doc.elements_named(name).last()) else {
            let root = doc.elements().first().ok_or_else(|| error(&"empty"))?;
            let end = if root.self_closing { root.end_off } else { text[..root.end_off + shift].rfind("</").unwrap_or(0) - shift } + shift;
            return Ok(Self { name: name.to_owned(), head: text[..end].to_owned(), rows: vec![], tail: text[end..].to_owned() });
        };

        let end = doc.elements()[last].end_off + shift;
        let end = end + text[end..].len() - text[end..].trim_start().len();
        let ends = starts.iter().skip(1).chain([&end]);
        let rows: Vec<Arc<Row>> = starts.iter().zip(ends).map(|(&a, &b)| Row::new(Arc::from(&text[a..b]))).collect();
        let table = Self { name: name.to_owned(), head: text[..first].to_owned(), rows, tail: text[end..].to_owned() };
        match table.rows.iter().map(|r| &r.text).find(|r| !r.trim_end().ends_with(&format!("</{name}>"))) {
            Some(row) => Err(error(&format!("not a row: {}", row.chars().take(80).collect::<String>()))),
            None => Ok(table),
        }
    }

    /// The file's bytes.
    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        self.rows.iter().for_each(|r| out.push_str(&r.text));
        out.push_str(&self.tail);
        out.into_bytes()
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The value of a row's column (its name's case aside); none when the row does not have it.
    #[must_use]
    pub fn get(&self, row: usize, column: &str) -> Option<String> {
        let row = self.rows.get(row)?;
        let (a, b) = row.value_span(column)?;
        Some(String::from_utf8_lossy(&decode_entities(&row.text.as_bytes()[a..b])).into_owned())
    }

    /// Changes a row's value, or adds the column to it.
    pub fn set(&mut self, row: usize, column: &str, value: &str) {
        let Some(was) = self.rows.get(row) else { return };
        let text = &was.text;
        if self.get(row, column).as_deref() == Some(value) {
            return;
        }

        let value = escape(value);
        let new = if let Some((a, b)) = was.value_span(column) {
            format!("{}{value}{}", &text[..a], &text[b..])
        } else {
            let end = text.rfind("</").unwrap_or(text.len());
            format!("{}<{column}>{value}</{column}>{}{}", &text[..end], self.newline(), &text[end..])
        };
        self.rows[row] = Row::new(new.into());
    }

    /// Adds a row at the end.
    pub fn push(&mut self, values: &[(&str, String)]) {
        let nl = self.newline();
        if !self.tail.contains("</")
            && let Some(end) = self.head.rfind("/>")
        {
            self.tail = format!("</dataroot>{}", &self.head[end + 2..]);
            self.head.replace_range(end.., ">");
        }

        let mut text = format!("<{}>{nl}", self.name);
        for (column, value) in values {
            text.push_str(&format!("<{column}>{}</{column}>{nl}", escape(value)));
        }
        text.push_str(&format!("</{}>{nl}", self.name));
        if self.rows.is_empty() && !self.head.ends_with('\n') {
            self.head.push_str(nl);
        }
        self.rows.push(Row::new(text.into()));
    }

    /// Adds a copy of a row at the end, without what tells the row apart in the kit (its tag's attributes). Its place.
    pub fn duplicate(&mut self, row: usize) -> Option<usize> {
        let text = self.rows.get(row)?.text.clone();
        let end = tag_end(&text, 0)?;
        self.rows.push(Row::new(format!("<{}>{}", self.name, &text[end..]).into()));
        Some(self.rows.len() - 1)
    }

    /// Takes a row out: its text, for [`Self::insert_text`] to put back.
    pub fn remove(&mut self, row: usize) -> Arc<str> {
        self.rows.remove(row).text.clone()
    }

    /// Puts back a row taken out.
    pub fn insert_text(&mut self, row: usize, text: Arc<str>) {
        self.rows.insert(row.min(self.rows.len()), Row::new(text));
    }

    /// Keeps the rows `keep` is true for.
    pub fn retain(&mut self, mut keep: impl FnMut(&Self, usize) -> bool) {
        let kept: Vec<bool> = (0..self.rows.len()).map(|i| keep(self, i)).collect();
        let mut kept = kept.into_iter();
        self.rows.retain(|_| kept.next().unwrap_or(true));
    }

    fn newline(&self) -> &'static str {
        if self.head.contains("\r\n") { "\r\n" } else { "\n" }
    }
}

fn escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Where a tag that starts at `at` ends (past its `>`), an attribute's own `>` skipped.
fn tag_end(text: &str, at: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text.as_bytes().iter().enumerate().skip(at) {
        match (quote, c) {
            (None, b'>') => return Some(i + 1),
            (None, b'"' | b'\'') => quote = Some(*c),
            (Some(q), c) if q == *c => quote = None,
            _ => {}
        }
    }
    None
}

/// The columns with a value in a row's text, in its order.
fn columns(row: &str) -> Vec<Column> {
    let mut out = vec![];
    let mut next = |at: usize| {
        let start = at + row[at..].find('<')?;
        let end = tag_end(row, start)?;
        let tag = &row[start + 1..end - 1];
        if tag.starts_with('/') {
            return None;
        }

        let name = tag.split(|c: char| c.is_whitespace() || c == '/').next()?;
        if tag.ends_with('/') {
            return Some(end);
        }

        let close = end + row[end..].find(&format!("</{name}>"))?;
        let name_at = start as u32 + 1;
        out.push(((name_at, name_at + name.len() as u32), (end as u32, close as u32)));
        Some(close + name.len() + 3)
    };
    let mut at = tag_end(row, 0);
    while let Some(a) = at {
        at = next(a);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<dataroot revision=\"2\">\r\n<edit_uuid>a</edit_uuid>\r\n<units record_uuid=\"{1}\">\r\n<ID>1</ID>\r\n<note state=\"a > b\">x &amp; y</note>\r\n<gap/>\r\n</units>\r\n<units record_uuid=\"{2}\">\r\n<ID>2</ID>\r\n<note></note>\r\n</units>\r\n</dataroot>\r\n";

    fn table() -> TableXml {
        TableXml::parse("units", FILE.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn a_table_is_written_as_it_was_read() {
        assert_eq!(table().save(), FILE.as_bytes());
        for empty in ["<dataroot><edit_uuid>a</edit_uuid></dataroot>\r\n", "\u{feff}<dataroot>\r\n</dataroot>", "\u{feff}<dataroot/>"] {
            assert_eq!(TableXml::parse("units", empty.as_bytes().to_vec()).unwrap().save(), empty.as_bytes());
        }

        let marked = format!("\u{feff}{FILE}");
        let t = TableXml::parse("units", marked.clone().into_bytes()).unwrap();
        assert_eq!((t.get(1, "ID").as_deref(), t.save()), (Some("2"), marked.into_bytes()));
    }

    #[test]
    fn an_edit_changes_its_value_alone() {
        let mut t = table();
        assert_eq!((t.len(), t.get(0, "note").as_deref(), t.get(1, "id").as_deref()), (2, Some("x & y"), Some("2")));
        t.set(0, "note", "x & y");
        assert_eq!(t.save(), FILE.as_bytes());
        t.set(0, "note", "z < 1");
        assert_eq!(String::from_utf8(t.save()).unwrap(), FILE.replace("x &amp; y", "z &lt; 1"));
        t.set(0, "note", "x & y");
        let row = t.remove(1);
        assert_eq!(t.len(), 1);
        t.insert_text(1, row);
        assert_eq!(t.save(), FILE.as_bytes());
    }

    #[test]
    fn a_new_row_reads_back() {
        let mut t = table();
        t.push(&[("ID", "3".to_owned()), ("note", "<&>".to_owned())]);
        t.set(2, "extra", "e");
        let again = TableXml::parse("units", t.save()).unwrap();
        assert_eq!(again, t);
        assert_eq!((again.get(2, "note").as_deref(), again.get(2, "extra").as_deref()), (Some("<&>"), Some("e")));
        for mut t in [TableXml::new("units"), TableXml::parse("units", b"<dataroot/>".to_vec()).unwrap()] {
            t.push(&[("ID", "1".to_owned())]);
            assert_eq!(TableXml::parse("units", t.save()).unwrap(), t);
        }
    }

    #[test]
    fn other_records_among_the_rows_are_refused() {
        let odd = FILE.replacen("</units>\r\n", "</units>\r\n<other>1</other>\r\n", 1);
        assert!(TableXml::parse("units", odd.into_bytes()).is_err());
    }
}
