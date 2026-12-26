//! A panel's data pack: the Lua table literal its script publishes with `set_context_value("<script id>", <table>)`. The script is not
//! run; its table literal is read: strings, numbers, booleans and nil, nested tables, the field
//! forms `["k"] = v`, `k = v` and positional `v`. A table of positional values only is a list. What a field that is no literal (a variable, a
//! call, a sum) comes to is not known: the table is without it, a list has nil in its place.

use std::rc::Rc;

use crate::cco::Val;

struct Cursor<'a> {
    s: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn at(&self, k: usize) -> u8 {
        self.s.get(self.i + k).copied().unwrap_or(0)
    }

    fn starts(&self, p: &[u8]) -> bool {
        self.s[self.i.min(self.s.len())..].starts_with(p)
    }

    /// Whitespace and `--` / `--[[ ]]` comments.
    fn ws(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }

            if self.starts(b"--") {
                self.i += 2;
                if self.long_string().is_some() {
                    continue;
                }

                self.i = self.s[self.i..].iter().position(|&b| b == b'\n').map_or(self.s.len(), |p| self.i + p + 1);
                continue;
            }

            break;
        }
    }

    /// `[[ ]]`, `[=[ ]=]`, ...: the text as it stands, without a line break right after the opening.
    fn long_string(&mut self) -> Option<String> {
        let rest = self.s[self.i.min(self.s.len())..].strip_prefix(b"[")?;
        let level = rest.iter().take_while(|&&b| b == b'=').count();
        let text = rest[level..].strip_prefix(b"[")?;
        let close = [b"]".as_slice(), &rest[..level], b"]"].concat();
        let end = text.windows(close.len()).position(|w| w == close);
        self.i = end.map_or(self.s.len(), |p| self.i + level + 2 + p + close.len());
        let text = String::from_utf8_lossy(&text[..end.unwrap_or(text.len())]);
        Some(text.strip_prefix("\r\n").or(text.strip_prefix('\n')).unwrap_or(&text).to_owned())
    }

    fn string(&mut self) -> String {
        let quote = self.s[self.i];
        self.i += 1;
        let mut out = vec![];
        while self.i < self.s.len() {
            let ch = self.s[self.i];
            self.i += 1;
            if ch == b'\\' {
                let Some(&n) = self.s.get(self.i) else { break };
                self.i += 1;
                out.push(match n {
                    b'n' => b'\n',
                    b't' => b'\t',
                    other => other,
                });
            } else if ch == quote {
                break;
            } else {
                out.push(ch);
            }
        }

        String::from_utf8_lossy(&out).into_owned()
    }

    /// A literal; None for any other expression, which is passed over.
    fn value(&mut self, depth: u32) -> Option<Val> {
        self.ws();
        let literal = match self.at(0) {
            b'"' | b'\'' => Some(Val::Str(self.string())),
            b'[' => self.long_string().map(Val::Str),
            b'{' if depth < 64 => Some(self.table(depth + 1)),
            _ => self.word(),
        };
        self.ws();
        if self.i >= self.s.len() || matches!(self.at(0), b',' | b';' | b'}' | b']') {
            return literal;
        }

        // It goes on (`"a" .. b`, `self:count()`).
        self.pass_over();
        None
    }

    /// `true`, `false`, `nil` or a number.
    fn word(&mut self) -> Option<Val> {
        let start = self.i;
        while self.at(0).is_ascii_alphanumeric() || matches!(self.at(0), b'_' | b'.' | b'-' | b'+') {
            self.i += 1;
        }

        match std::str::from_utf8(&self.s[start..self.i]).ok()? {
            "true" => Some(Val::Bool(true)),
            "false" => Some(Val::Bool(false)),
            "nil" => Some(Val::Nil),
            // Not by its letters: `inf` and `nan` are names in Lua.
            t if t.starts_with(|c: char| !c.is_ascii_alphabetic()) => t.parse().ok().map(Val::Num),
            _ => None,
        }
    }

    /// To the end of an expression: a `,`, a `;` or a closing bracket that is not of its own.
    fn pass_over(&mut self) {
        let mut open = 0;
        loop {
            self.ws();
            match self.at(0) {
                _ if self.i >= self.s.len() => return,
                b'"' | b'\'' => {
                    self.string();
                    continue;
                }

                b'[' if self.long_string().is_some() => continue,
                b'(' | b'[' | b'{' => open += 1,
                b',' | b';' | b')' | b']' | b'}' if open == 0 => return,
                b')' | b']' | b'}' => open -= 1,
                _ => {}
            }

            self.i += 1;
        }
    }

    fn table(&mut self, depth: u32) -> Val {
        self.i += 1;
        let mut obj: Vec<(String, Val)> = vec![];
        let mut arr: Vec<Val> = vec![];
        let mut is_array = true;
        loop {
            self.ws();
            if self.i >= self.s.len() {
                break;
            }

            if self.at(0) == b'}' {
                self.i += 1;
                break;
            }

            let before = self.i;
            // None: positional; Some(None): a key that is no literal.
            let mut key: Option<Option<String>> = None;
            if self.at(0) == b'[' && !matches!(self.at(1), b'[' | b'=') {
                self.i += 1;
                self.ws();
                let k = self.value(depth);
                self.ws();
                if self.at(0) == b']' {
                    self.i += 1;
                }

                self.ws();
                if self.at(0) == b'=' {
                    self.i += 1;
                }

                key = Some(k.map(|k| k.to_text()));
            } else {
                // `name = v`, else a positional value.
                let save = self.i;
                let first = self.at(0);
                if first.is_ascii_alphabetic() || first == b'_' {
                    let mut j = self.i;
                    while j < self.s.len() && (self.s[j].is_ascii_alphanumeric() || self.s[j] == b'_') {
                        j += 1;
                    }

                    let name = String::from_utf8_lossy(&self.s[self.i..j]).into_owned();
                    self.i = j;
                    self.ws();
                    if self.at(0) == b'=' && self.at(1) != b'=' {
                        self.i += 1;
                        key = Some(Some(name));
                    } else {
                        self.i = save;
                    }
                }
            }

            let v = self.value(depth);

            // Something no field form reads: skip it rather than loop.
            if self.i == before {
                self.i += 1;
                continue;
            }

            is_array &= key.is_none();
            match (key, v) {
                (None, v) => arr.push(v.unwrap_or(Val::Nil)),
                (Some(Some(k)), Some(v)) => match obj.iter_mut().find(|(kk, _)| *kk == k) {
                    Some(slot) => slot.1 = v,
                    None => obj.push((k, v)),
                },
                _ => {}
            }

            self.ws();
            if matches!(self.at(0), b',' | b';') {
                self.i += 1;
            }
        }

        if is_array { Val::List(Rc::new(arr)) } else { Val::Map(Rc::new(obj)) }
    }
}

/// A Lua table literal: the text from its first `{` on.
pub fn parse_table(text: &str) -> Option<Val> {
    let open = text.find('{')?;
    let mut c = Cursor { s: text.as_bytes(), i: open };
    Some(c.table(0))
}

/// The call that publishes a script's data for a layout: `set_context_value("<script id>", <table>)`.
pub const PUBLISH: &str = "set_context_value";

/// What follows the id in the first [`PUBLISH`] call for `script_id`, spaces allowed wherever Lua allows them: `, <table>)`.
fn published_value<'a>(text: &'a str, script_id: &str) -> Option<&'a str> {
    text.match_indices(PUBLISH).find_map(|(at, call)| {
        let arg = text[at + call.len()..].trim_start().strip_prefix('(')?.trim_start();
        let quote = arg.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        Some(arg[1..].strip_prefix(script_id)?.strip_prefix(quote)?.trim_start())
    })
}

/// A character of a Lua name.
fn in_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The data pack a script publishes for `script_id`: the table its [`PUBLISH`] call passes, written there or as the variable's
/// `<name> = { ... }` literal (another `*data_pack` of the script is not taken for it).
pub fn extract_data_pack(text: &str, script_id: &str) -> Option<Val> {
    let value = published_value(text, script_id)?.strip_prefix(',')?.trim_start();
    if value.starts_with('{') {
        return parse_table(value);
    }

    let path = &value[..value.find(|c: char| !in_name(c) && c != '.').unwrap_or(value.len())];
    let name = path.rsplit('.').next().filter(|n| !n.is_empty())?;

    // `<name> = {` (or `<table>.<name> = {`), not part of a longer name.
    text.match_indices(name)
        .filter(|(at, _)| !text[..*at].ends_with(in_name))
        .find_map(|(at, _)| assigned_table(text, at + name.len()))
        .and_then(parse_table)
}

/// The text from the `{` of ` = {` on, when that follows the name that ends at `end`.
fn assigned_table(text: &str, end: usize) -> Option<&str> {
    let value = text[end..].trim_start().strip_prefix('=')?.trim_start();
    value.starts_with('{').then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables() {
        let t = parse_table(
            r#"{ title = "Hi\n", n = 3, ["two words"] = true, list = { 1, 'b', nil }, -- a comment
            nested = { x = { y = -1.5 } }; --[[ block ]] last = false }"#,
        )
        .unwrap();
        assert_eq!(t.get("title"), Some(&Val::str("Hi\n")));
        assert_eq!(t.get("n"), Some(&Val::Num(3.0)));
        assert_eq!(t.get("two words"), Some(&Val::Bool(true)));
        assert_eq!(t.get("list"), Some(&Val::List(Rc::new(vec![Val::Num(1.0), Val::str("b"), Val::Nil]))));
        assert_eq!(t.get("nested").and_then(|n| n.get("x")).and_then(|x| x.get("y")), Some(&Val::Num(-1.5)));
        assert_eq!(t.get("last"), Some(&Val::Bool(false)));
    }

    #[test]
    fn what_a_script_works_out_is_not_known() {
        let t = parse_table(
            r#"{ n = #rows, a = "x" .. key, b = self:count({ 1, 2 }, "}"), c = 2 + 2, d = nan, [KEY] = 1, "one", two(), last = -4 }"#,
        )
        .unwrap();
        for k in ["n", "a", "b", "c", "d"] {
            assert_eq!(t.get(k), None, "{k}");
        }

        assert_eq!(t.get("last"), Some(&Val::Num(-4.0)));
        assert_eq!(
            parse_table("{ 1, two(3, [[it's }]]), [==[it's ]] }]==], --[=[ no, ]] ]=] 6 }"),
            Some(Val::List(Rc::new(vec![Val::Num(1.0), Val::Nil, Val::str("it's ]] }"), Val::Num(6.0)])))
        );
    }

    #[test]
    fn data_packs() {
        let script = r#"
local panel = {}
panel.ach_data_pack = {
    rows = { { key = "first_blood", done = true }, { key = "veteran", done = false } },
    count = 2,
}
function panel:open()
    effect.set_context_value( "ironic_achievements", self.ach_data_pack )
end
"#;
        let pack = extract_data_pack(script, "ironic_achievements").unwrap();
        assert_eq!(pack.get("count"), Some(&Val::Num(2.0)));
        assert_eq!(
            crate::cco::eval_expr("TableValue.rows.Size", &crate::cco::Scope { data_pack: Some(pack), ..Default::default() }, None),
            Some(Val::Num(2.0))
        );
        assert!(extract_data_pack(script, "other").is_none(), "no call for the id");
        assert!(extract_data_pack("local x = 1", "id").is_none());
    }

    #[test]
    fn a_script_with_a_byte_order_mark() {
        // A character of three bytes right before the name, and no name in the call.
        let script = "\u{feff}data_pack = { n = 1 }\nset_context_value(\"id\", { n = 2 })\nset_context_value(\"it\", data_pack)";
        assert_eq!(extract_data_pack(script, "id").and_then(|p| p.get("n").cloned()), Some(Val::Num(2.0)));
        assert_eq!(extract_data_pack(script, "it").and_then(|p| p.get("n").cloned()), Some(Val::Num(1.0)));
    }

    #[test]
    fn a_table_written_in_the_call() {
        let script = "set_context_value ( 'id' , { n = 1 } )\nother_data_pack = { n = 2 }";
        assert_eq!(extract_data_pack(script, "id").and_then(|p| p.get("n").cloned()), Some(Val::Num(1.0)));
        assert!(extract_data_pack(script, "i").is_none() && extract_data_pack(script, "idx").is_none());
    }

    #[test]
    fn a_script_cut_off_in_an_escape() {
        assert!(parse_table(r#"{ ["a\"#).is_some());
    }
}
