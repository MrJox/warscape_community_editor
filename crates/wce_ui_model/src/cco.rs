//! The layouts' context expressions (Cco `context_function_id`s), evaluated against the data the editor has. Not the game's
//! engine: a string-level reading of the expressions the layouts use, over the scope a preview can build (the player's
//! faction from the DB, the literal tables of a panel's script, a list's row).
//!
//! The rule that keeps it honest: what cannot be decided stays undecided (`None`), and the layout's static XML wins (its placeholder text
//! and pictures, its authored state and visibility). It never hides on "don't know". Conditions are three-valued: `Some(true)`,
//! `Some(false)`, `None`.

use std::collections::HashMap;
use std::rc::Rc;

/// A value of the data, as Lua has them; a value nothing is known of is no `Val` but `None`.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Rc<Vec<Val>>),
    /// An object, its keys in order.
    Map(Rc<Vec<(String, Val)>>),
}

impl Val {
    pub fn map(pairs: Vec<(&str, Val)>) -> Self {
        Val::Map(Rc::new(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()))
    }

    pub fn str(s: impl Into<String>) -> Self {
        Val::Str(s.into())
    }

    /// A field of an object.
    pub fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Whether a condition that comes to this value holds.
    pub fn truthy(&self) -> bool {
        match self {
            Val::Nil => false,
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0 && !n.is_nan(),
            Val::Str(s) => !s.is_empty(),
            Val::List(_) | Val::Map(_) => true,
        }
    }

    /// The value as a label shows it (a whole number without a decimal point).
    pub fn to_text(&self) -> String {
        match self {
            Val::Nil => "null".into(),
            Val::Bool(b) => b.to_string(),
            // `+ 0.0`: not "-0".
            Val::Num(n) => (n + 0.0).to_string(),
            Val::Str(s) => s.clone(),
            Val::List(l) => l.iter().map(|v| if *v == Val::Nil { String::new() } else { v.to_text() }).collect::<Vec<_>>().join(","),
            Val::Map(_) => "[object Object]".into(),
        }
    }

    /// The value as a number: 0 for none and an empty text, NaN for what is no number.
    pub fn to_number(&self) -> f64 {
        match self {
            Val::Nil => 0.0,
            Val::Bool(b) => f64::from(u8::from(*b)),
            Val::Num(n) => *n,
            Val::Str(s) => {
                let t = s.trim();
                if t.is_empty() { 0.0 } else { t.parse().unwrap_or(f64::NAN) }
            }
            Val::List(l) if l.is_empty() => 0.0,
            Val::List(l) if l.len() == 1 => l[0].to_number(),
            _ => f64::NAN,
        }
    }
}

/// A row of a list: its key and value.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub value: Val,
}

/// A table (list or object) as its rows in order.
pub fn to_entries(v: Option<&Val>) -> Vec<Entry> {
    match v {
        Some(Val::List(l)) => l.iter().enumerate().map(|(i, v)| Entry { key: i.to_string(), value: v.clone() }).collect(),
        Some(Val::Map(m)) => m.iter().map(|(k, v)| Entry { key: k.clone(), value: v.clone() }).collect(),
        _ => vec![],
    }
}

/// A script table as CcoScriptObject nodes: each row a `{ Key, Value }`, a table value its own node list.
pub fn script_nodes(v: Option<&Val>) -> Vec<Val> {
    to_entries(v)
        .into_iter()
        .map(|e| {
            let value =
                if matches!(e.value, Val::List(_) | Val::Map(_)) { Val::List(Rc::new(script_nodes(Some(&e.value)))) } else { e.value };
            Val::map(vec![("Key", Val::Str(e.key)), ("Value", value)])
        })
        .collect()
}

/// What an expression is evaluated against.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    /// The connected script's published table.
    pub data_pack: Option<Val>,

    /// The list row being bound, and its key.
    pub entry: Option<Val>,
    pub entry_key: Option<String>,

    /// The component's own `id` (`self.Id` outside a list).
    pub self_id: Option<String>,

    /// The enclosing row for `this` inside Filter / FirstContext.
    pub this_entry: Option<Val>,

    /// Named contexts: `PlayersFaction`, a ContextPropagator's sub-contexts, lambda parameters, `__postKey`.
    pub vars: Rc<HashMap<String, Val>>,

    /// The DB's effect bundles (`EffectBundleFromKey`).
    pub effects: Option<Rc<crate::effects::EffectDb>>,
}

impl Scope {
    fn with_var(&self, name: &str, v: Val) -> Scope {
        let mut vars = (*self.vars).clone();
        vars.insert(name.to_owned(), v);
        Scope { vars: Rc::new(vars), ..self.clone() }
    }

    /// The scope a callback of context type `object_id` is evaluated in: a context of that type a ContextPropagator bound
    /// (`EffectBundleFromKey(...)` binds a `CcoEffectBundle`) is its row; the others keep the row they had.
    pub fn for_object(&self, object_id: Option<&str>) -> Scope {
        match object_id.and_then(|o| self.vars.get(&typed_var(o))) {
            Some(v) => Scope { entry: Some(v.clone()), entry_key: None, ..self.clone() },
            None => self.clone(),
        }
    }
}

/// The var a propagated context of a type is kept in.
fn typed_var(object_id: &str) -> String {
    format!("__ctx:{object_id}")
}

/// The game's loc strings (`Loc(...)`), when the caller has them.
pub type Loc<'a> = Option<&'a HashMap<String, String>>;

// ---- splitting the text

/// An expression split at a top-level operator (outside quotes and parentheses).
pub fn split_top(expr: &str, op: &str) -> Vec<String> {
    let mut parts = vec![];
    let (mut depth, mut in_str, mut q) = (0i32, false, ' ');
    let mut cur = String::new();
    let mut i = 0;
    while i < expr.len() {
        let ch = expr[i..].chars().next().unwrap_or(' ');
        if in_str {
            cur.push(ch);
            if ch == q {
                in_str = false;
            }

            i += ch.len_utf8();
            continue;
        }

        if ch == '"' || ch == '\'' {
            in_str = true;
            q = ch;
            cur.push(ch);
            i += 1;
            continue;
        }

        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
        }

        if depth == 0 && expr[i..].starts_with(op) {
            parts.push(std::mem::take(&mut cur));
            i += op.len();
            continue;
        }

        cur.push(ch);
        i += ch.len_utf8();
    }

    parts.push(cur);
    parts
}

/// A ref chain split at its top-level dots.
pub fn split_dots(expr: &str) -> Vec<String> {
    split_top(expr, ".")
}

/// A leading `Name(...)`: the name, the argument text and what follows the closing parenthesis.
pub fn head_call(expr: &str) -> Option<(String, String, String)> {
    let name_end = expr.find('(')?;
    let name = &expr[..name_end];
    if name.is_empty()
        || !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }

    let (mut depth, mut in_str, mut q) = (0i32, false, ' ');
    for (i, ch) in expr[name_end..].char_indices() {
        let i = i + name_end;
        if in_str {
            if ch == q {
                in_str = false;
            }

            continue;
        }

        match ch {
            '"' | '\'' => {
                in_str = true;
                q = ch;
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((name.to_owned(), expr[name_end + 1..i].to_owned(), expr[i + 1..].to_owned()));
                }
            }
            _ => {}
        }
    }

    None
}

/// The whole expression is one pair of balanced parentheses.
pub fn is_wrapped(e: &str) -> bool {
    if !e.starts_with('(') || !e.ends_with(')') {
        return false;
    }

    let (mut depth, mut in_str, mut q) = (0i32, false, ' ');
    let n = e.len();
    for (i, ch) in e.char_indices() {
        if in_str {
            if ch == q {
                in_str = false;
            }

            continue;
        }

        match ch {
            '"' | '\'' => {
                in_str = true;
                q = ch;
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && i < n - 1 {
                    return false;
                }
            }
            _ => {}
        }
    }

    true
}

/// A quoted string literal's text.
fn literal(p: &str) -> Option<&str> {
    for q in ['"', '\''] {
        if p.len() >= 2 && p.starts_with(q) && p.ends_with(q) && !p[1..p.len() - 1].contains(q) {
            return Some(&p[1..p.len() - 1]);
        }
    }

    None
}

/// The text of the first quoted argument (`"k"`), the argument starting with it.
fn first_quoted(arg: &str) -> Option<&str> {
    let a = arg.trim_start().strip_prefix('"')?;
    let end = a.find('"')?;
    (end > 0).then(|| &a[..end])
}

/// A call `Name(args)` making up the whole segment: its argument text.
fn whole_call<'a>(seg: &'a str, name: &str) -> Option<&'a str> {
    let rest = seg.strip_prefix(name)?.strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn is_ident(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_number_literal(s: &str) -> bool {
    let t = s.strip_prefix('-').unwrap_or(s);
    let mut parts = t.splitn(2, '.');
    let int = parts.next().unwrap_or("");
    let frac = parts.next();
    !int.is_empty()
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.is_none_or(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
}

/// `ScriptObjectContext("<id>").` prefixes at the top level taken out (the single-pack rule: the panel's own data pack stands for them).
fn strip_top_script_objects(expr: &str) -> String {
    const HEAD: &str = "ScriptObjectContext(";
    let mut out = String::with_capacity(expr.len());
    let (mut depth, mut in_str) = (0i32, false);
    let mut i = 0;
    while i < expr.len() {
        let ch = expr[i..].chars().next().unwrap_or(' ');
        if in_str {
            out.push(ch);
            if ch == '"' {
                in_str = false;
            }

            i += ch.len_utf8();
            continue;
        }

        if depth == 0
            && expr[i..].starts_with(HEAD)
            && (i == 0 || !expr[..i].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_'))
        {
            // `ScriptObjectContext( "id" ).`
            let rest = &expr[i + HEAD.len()..];
            let t = rest.trim_start();
            if let Some(a) = t.strip_prefix('"')
                && let Some(end) = a.find('"')
            {
                let after = a[end + 1..].trim_start();
                if let Some(after) = after.strip_prefix(')')
                    && let Some(after) = after.strip_prefix('.')
                {
                    i = expr.len() - after.len();
                    continue;
                }
            }
        }

        match ch {
            '"' => in_str = true,
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }

        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

// ---- evaluating

/// How deep calls may be nested in an expression (the game's own go to 7): one nested deeper stays undecided.
const MAX_NESTING: u32 = 64;

/// A dotted ref chain with its accessors (ValueForKey, HasValueForKey, Size, Filter, FirstContext).
fn ref_chain(expr: &str, scope: &Scope, loc: Loc, depth: u32) -> Option<Val> {
    let segs = split_dots(&strip_top_script_objects(expr));
    let sub = |e: &Entry| Scope {
        entry: Some(e.value.clone()),
        entry_key: Some(e.key.clone()),
        this_entry: scope.entry.clone().or_else(|| scope.this_entry.clone()),
        ..scope.clone()
    };
    let rows = |v: &Val| matches!(v, Val::List(_) | Val::Map(_)).then(|| to_entries(Some(v)));
    let mut cur: Option<Val> = None;
    for (idx, seg) in segs.iter().enumerate() {
        let seg = seg.trim();
        let vfk = whole_call(seg, "ValueForKey").and_then(first_quoted);
        if idx == 0 {
            // `EffectBundleFromKey(<expr>)`: the bundle's record (its loc text, its effects).
            if let Some(arg) = whole_call(seg, "EffectBundleFromKey") {
                cur = match value(arg, scope, loc, depth + 1) {
                    Some(Val::Str(k)) if !k.is_empty() => Some(crate::effects::EffectDb::bundle_record(scope.effects.as_deref(), &k, loc)),
                    _ => None,
                };
                continue;
            }

            cur = if seg == "TableValue" {
                scope.data_pack.clone()
            } else if seg == "this" {
                scope.this_entry.clone().or_else(|| scope.entry.clone())
            } else if seg == "self" {
                Some(Val::map(vec![("Id", Val::str(scope.entry_key.clone().or_else(|| scope.self_id.clone()).unwrap_or_default()))]))
            } else if seg == "Internal" {
                scope.entry.clone()
            } else if let Some(v) = scope.vars.get(seg) {
                Some(v.clone())
            } else if let Some(k) = vfk {
                scope.entry.as_ref().and_then(|e| e.get(k)).cloned()
            } else {
                scope.entry.as_ref().and_then(|e| e.get(seg)).cloned()
            };
            continue;
        }

        if let Some(k) = vfk {
            cur = cur.as_ref().and_then(|c| c.get(k)).cloned();
        } else if let Some(k) = seg.strip_prefix("HasValueForKey(").and_then(first_quoted) {
            cur = cur.as_ref().map(|c| Val::Bool(c.get(k).is_some()));
        } else if seg == "Size" {
            cur = cur.as_ref().and_then(rows).map(|r| Val::Num(r.len() as f64));
        } else if let Some(cond) = whole_call(seg, "Filter") {
            // A row whose condition is undecided leaves the whole list undecided.
            let mut kept = vec![];
            for e in rows(cur.as_ref()?)? {
                if condition(cond, &sub(&e), depth + 1)? {
                    kept.push(e.value);
                }
            }

            cur = Some(Val::List(Rc::new(kept)));
        } else if let Some(cond) = whole_call(seg, "FirstContext") {
            let mut found = Val::Nil;
            for e in rows(cur.as_ref()?)? {
                if condition(cond, &sub(&e), depth + 1)? {
                    found = e.value;
                    break;
                }
            }

            cur = Some(found);
        } else {
            cur = cur.as_ref().and_then(|c| c.get(seg)).cloned();
        }
    }

    cur
}

/// An expression's value: `+` (a sum or a joined text), literals, the functions the layouts use, ref chains. `None`: undecided.
pub fn eval_expr(expr: &str, scope: &Scope, loc: Loc) -> Option<Val> {
    value(expr, scope, loc, 0)
}

/// [`eval_expr`], `depth` calls deep in the expression.
fn value(expr: &str, scope: &Scope, loc: Loc, depth: u32) -> Option<Val> {
    let expr = expr.trim();
    if expr.is_empty() || depth > MAX_NESTING {
        return None;
    }

    // A lambda `( a = e1, b = e2 ) => body`.
    let arrow = split_top(expr, "=>");
    if arrow.len() >= 2 && arrow[0].trim().starts_with('(') && arrow[0].trim().ends_with(')') {
        let params = arrow[0].trim();
        let params = &params[1..params.len() - 1];
        let body = arrow[1..].join("=>");
        let mut s = scope.clone();
        for a in split_top(params, ",") {
            if let Some((name, init)) = a.split_once('=')
                && is_ident(name.trim())
                && !init.trim().is_empty()
            {
                let v = value(init, &s, loc, depth + 1)?;
                s = s.with_var(name.trim(), v);
            }
        }

        return value(&body, &s, loc, depth + 1);
    }

    let parts = split_top(expr, "+");
    if parts.len() > 1 {
        let mut vals = vec![];
        for p in parts {
            vals.push(value(&p, scope, loc, depth + 1).filter(|v| *v != Val::Nil)?);
        }

        // Numbers add up (`ExperienceLevel + 1`); with a text among them the parts are joined.
        let sum = vals.iter().try_fold(0.0, |sum, v| if let Val::Num(n) = v { Some(sum + n) } else { None });
        return Some(sum.map_or_else(|| Val::Str(vals.iter().map(Val::to_text).collect()), Val::Num));
    }

    if let Some(l) = literal(expr) {
        return Some(Val::str(l));
    }

    if is_number_literal(expr) {
        return expr.parse().ok().map(Val::Num);
    }

    match expr {
        "true" => return Some(Val::Bool(true)),
        "false" => return Some(Val::Bool(false)),
        "nil" => return Some(Val::Nil),
        _ => {}
    }

    if let Some((name, arg, rest)) = head_call(expr)
        && rest.is_empty()
    {
        let args = || split_top(&arg, ",");
        match name.as_str() {
            "GetIfElse" if args().len() == 3 => {
                let a = args();
                return value(if condition(&a[0], scope, depth + 1)? { &a[1] } else { &a[2] }, scope, loc, depth + 1);
            }
            "GetIf" if args().len() == 2 => {
                let a = args();
                return if condition(&a[0], scope, depth + 1)? { value(&a[1], scope, loc, depth + 1) } else { Some(Val::str("")) };
            }
            "IsContextValid" => return value(&arg, scope, loc, depth + 1).map(|v| is_valid(&v)),
            "Format" => {
                let a = args();
                let Some(Val::Str(fmt)) = value(&a[0], scope, loc, depth + 1) else { return None };
                return format_text(&fmt, |i| value(a.get(i + 1)?, scope, loc, depth + 1)).map(Val::Str);
            }
            "HasValueForKey" => {
                return Some(Val::Bool(scope.entry.as_ref()?.get(first_quoted(&arg)?).is_some()));
            }
            "IsInCategory" => {
                let k = first_quoted(&arg)?;
                let e = scope.entry.as_ref()?;
                return (e.get("__effect") == Some(&Val::Bool(true))).then(|| Val::Bool(e.get("Category") == Some(&Val::str(k))));
            }
            "Loc" | "ToUpper" | "ToNumber" | "RoundFloat" | "YearFormat" => {
                let a = value(&arg, scope, loc, depth + 1);
                return match name.as_str() {
                    "Loc" => match a {
                        Some(Val::Str(k)) => Some(Val::Str(
                            loc.and_then(|l| l.get(&k).or_else(|| l.get(&format!("random_localisation_strings_string_{k}"))).cloned())
                                .unwrap_or(k),
                        )),
                        _ => None,
                    },
                    "ToUpper" => a.filter(|v| *v != Val::Nil).map(|v| Val::Str(v.to_text().to_uppercase())),
                    "ToNumber" => {
                        let a = a.filter(|v| *v != Val::Nil)?;
                        Some(Val::Num(match a {
                            Val::Num(n) => n,
                            v => {
                                let n = Val::Str(v.to_text()).to_number();
                                if n.is_finite() { n } else { 0.0 }
                            }
                        }))
                    }
                    "RoundFloat" => match a {
                        Some(Val::Num(n)) => Some(Val::Num((n + 0.5).floor())),
                        Some(Val::Nil) | None => None,
                        v => v,
                    },
                    _ => a.filter(|v| *v != Val::Nil).map(|v| Val::Str(v.to_text())),
                };
            }
            _ => {}
        }
    }

    // `IsValidContext`: the row bound (without one it is not known what the game would bind); `<chain>.IsValidContext`: what the chain
    // resolves to.
    if expr == "IsValidContext" {
        return scope.entry.as_ref().map(is_valid);
    }

    if let Some(chain) = expr.strip_suffix(".IsValidContext") {
        return value(chain, scope, loc, depth + 1).map(|v| is_valid(&v));
    }

    ref_chain(expr, scope, loc, depth)
}

/// Whether a known value is a context.
fn is_valid(v: &Val) -> Val {
    Val::Bool(!matches!(v, Val::Nil | Val::Bool(false)))
}

/// `Format`'s text: `%s` / `%S` (a text), `%d`, `%+d`, `%.1f` and `%+.1f`, `%%`; `arg(i)` gives the i-th value. None when a value it uses is
/// undecided or a directive is another one. A `%` before anything but a letter, a digit or a sign stands for itself (`"%d%"`).
fn format_text(fmt: &str, arg: impl Fn(usize) -> Option<Val>) -> Option<String> {
    let mut out = String::new();
    let mut used = 0;
    let mut rest = fmt;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            out.push('%');
            rest = after;
            continue;
        }

        let (plus, spec) = rest.strip_prefix('+').map_or((false, rest), |r| (true, r));
        let decimals = spec.strip_prefix('.').map(|r| r.bytes().take_while(u8::is_ascii_digit).count());
        let conv = &spec[decimals.map_or(0, |n| n + 1)..];
        let Some(kind) = conv.chars().next().filter(char::is_ascii_alphanumeric) else {
            if plus || decimals.is_some() {
                return None;
            }

            out.push('%');
            continue;
        };
        let v = arg(used).filter(|v| *v != Val::Nil)?;
        used += 1;
        let text = match (kind, decimals) {
            ('s' | 'S' | 'd', None) => v.to_text(),
            ('f', Some(n)) if v.to_number().is_finite() => {
                format!("{:.*}", spec[1..=n].parse::<usize>().ok().filter(|p| *p <= 20)?, v.to_number())
            }
            _ => return None,
        };
        if plus && v.to_number() > 0.0 {
            out.push('+');
        }

        out.push_str(&text);
        rest = &conv[1..];
    }

    out.push_str(rest);
    Some(out)
}

/// A condition: `||` and `&&` (three-valued), the comparisons, parentheses, truthiness. `None`: undecided.
pub fn eval_condition(func: &str, scope: &Scope) -> Option<bool> {
    condition(func, scope, 0)
}

/// [`eval_condition`], `depth` calls deep in the expression.
fn condition(func: &str, scope: &Scope, depth: u32) -> Option<bool> {
    let mut expr = func.trim();
    while is_wrapped(expr) {
        expr = expr[1..expr.len() - 1].trim();
    }

    let ors = split_top(expr, "||");
    if ors.len() > 1 {
        let mut unknown = false;
        for o in &ors {
            match condition(o, scope, depth + 1) {
                Some(true) => return Some(true),
                None => unknown = true,
                _ => {}
            }
        }

        return if unknown { None } else { Some(false) };
    }

    let ands = split_top(expr, "&&");
    if ands.len() > 1 {
        let mut unknown = false;
        for a in &ands {
            match condition(a, scope, depth + 1) {
                Some(false) => return Some(false),
                None => unknown = true,
                _ => {}
            }
        }

        return if unknown { None } else { Some(true) };
    }

    for op in [">=", "<=", "!=", "==", ">", "<"] {
        let parts = split_top(expr, op);
        if parts.len() == 2 {
            let a = value(&parts[0], scope, None, depth + 1)?;
            let b = value(&parts[1], scope, None, depth + 1)?;
            let (x, y) = (a.to_number(), b.to_number());
            return Some(match op {
                "==" => a == b,
                "!=" => a != b,
                ">=" => x >= y,
                "<=" => x <= y,
                ">" => x > y,
                _ => x < y,
            });
        }
    }

    value(expr, scope, None, depth + 1).map(|v| v.truthy())
}

/// `{{CcoScriptObject:expr}}` / `{{CcoScriptTableNode:expr}}` tokens of a text evaluated; `{{tr:}}` kept for the loc pass; other tokens
/// (tooltip references, contexts the preview cannot read) dropped.
pub fn resolve_inline_tokens(text: &str, scope: &Scope, loc: Loc) -> String {
    if !text.contains("{{") {
        return text.to_owned();
    }

    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[i..]);
            return out;
        };
        let token = &after[..end];
        match token.split_once(':') {
            Some((kind, body)) if kind.chars().all(|c| c.is_ascii_alphabetic()) && !kind.is_empty() => match kind {
                "tr" => out.push_str(&rest[i..i + 2 + end + 2]),
                "CcoScriptObject" | "CcoScriptTableNode" => {
                    if let Some(v) = eval_expr(body, scope, loc).filter(|v| *v != Val::Nil) {
                        out.push_str(&v.to_text());
                    }
                }
                _ => {}
            },
            _ => out.push_str(&rest[i..i + 2 + end + 2]),
        }

        rest = &after[end + 2..];
    }

    out.push_str(rest);
    out
}

/// A ContextImageSetter's path, when it resolves to one.
pub fn eval_image_setter(func: &str, scope: &Scope) -> Option<String> {
    match eval_expr(func, scope, None) {
        Some(Val::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// A ContextTextLabel's text, when it resolves.
pub fn eval_text_label(func: &str, scope: &Scope, loc: Loc) -> Option<String> {
    eval_expr(func, scope, loc).filter(|v| *v != Val::Nil).map(|v| v.to_text())
}

/// A callback of a component, its expression decoded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Callback {
    pub id: String,
    pub object_id: Option<String>,
    pub func: Option<String>,

    /// Its `child_m_user_properties`: (name, value decoded).
    pub properties: Vec<(String, String)>,
}

/// The visibility a component's ContextVisibilitySetter / ContextTrashOnCondition decide: `Some(true)` show, `Some(false)` hide,
/// `None` undecided (the static flag stands).
pub fn script_visibility(callbacks: &[Callback], comp_id: Option<&str>, scope: &Scope) -> Option<bool> {
    for cb in callbacks {
        if cb.id != "ContextVisibilitySetter" && cb.id != "ContextTrashOnCondition" {
            continue;
        }

        let Some(f) = &cb.func else { continue };
        // A table row's condition needs a row.
        if cb.object_id.as_deref() == Some("CcoScriptTableNode") && scope.entry.is_none() {
            continue;
        }

        let s =
            Scope { self_id: scope.self_id.clone().or_else(|| comp_id.map(str::to_owned)), ..scope.for_object(cb.object_id.as_deref()) };
        match eval_condition(f, &s) {
            None => continue,
            Some(v) if cb.id == "ContextVisibilitySetter" => return Some(v),
            Some(true) => return Some(false),
            Some(false) => {}
        }
    }

    None
}

/// The state a ContextStateSetterConditional picks: the first state whose condition holds; its `fallback_state` when every condition
/// was decided false; else none (the authored state stays).
pub fn conditional_state_name(callbacks: &[Callback], scope: &Scope) -> Option<String> {
    for cb in callbacks.iter().filter(|c| c.id == "ContextStateSetterConditional") {
        let scope = &scope.for_object(cb.object_id.as_deref());
        let mut fallback = None;
        let mut all_decided = true;
        for (name, value) in &cb.properties {
            let is_event = name.strip_prefix("event").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
            if is_event || name == "ordered_states" {
                continue;
            }

            if name == "fallback_state" {
                fallback = Some(value.clone()).filter(|v| !v.is_empty());
                continue;
            }

            match eval_condition(value, scope) {
                Some(true) => {
                    let n = name
                        .split_once('.')
                        .filter(|(p, _)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                        .map_or(name.as_str(), |(_, n)| n);
                    return Some(n.to_owned());
                }
                None => all_decided = false,
                _ => {}
            }
        }

        if all_decided && fallback.is_some() {
            return fallback;
        }
    }

    None
}

/// A ContextPropagator's sub-context for the component's subtree: `GovermentPostForKey(self.Id)` (a court office: `__postKey`),
/// `Var: TableValue.T.FirstContext(L == this.F)` (a row of the data pack as `Var`). The component's `id` becomes `self.Id`.
pub fn propagate(callbacks: &[Callback], comp_id: Option<&str>, scope: &Scope) -> Scope {
    let mut s = scope.clone();
    if let Some(id) = comp_id {
        s.self_id = Some(id.to_owned());
    }

    for cb in callbacks.iter().filter(|c| c.id == "ContextPropagator") {
        let Some(f) = cb.func.as_deref().map(str::trim) else { continue };
        if f.replace(' ', "").contains("GovermentPostForKey(self.Id)") {
            if let Some(id) = comp_id {
                s = s.with_var("__postKey", Val::str(id));
            }

            continue;
        }

        // An effect bundle from the DB: the subtree's `CcoEffectBundle` context, for a descendant list over its `EffectList` and its
        // labels; the callbacks of other types keep their row. Only a bundle the effect tables know.
        if f.starts_with("EffectBundleFromKey(") {
            if let Some(rec) =
                eval_expr(f, &scope.for_object(cb.object_id.as_deref()), None).filter(|r| matches!(r.get("EffectList"), Some(Val::List(_))))
            {
                s = s.with_var(&typed_var("CcoEffectBundle"), rec);
            }

            continue;
        }

        // `Var: [ScriptObjectContext(..).]TableValue.T.FirstContext( L == this.F )`
        let Some((var, rhs)) = f.split_once(':') else { continue };
        let var = var.trim();
        if !is_ident(var) {
            continue;
        }

        let rhs = strip_top_script_objects(rhs.trim());
        let Some(rest) = rhs.strip_prefix("TableValue.") else { continue };
        let Some((table, call)) = rest.split_once('.') else { continue };
        let Some(cond) = whole_call(call.trim(), "FirstContext") else { continue };
        let Some((lhs, field)) = cond.split_once("==") else { continue };
        let (lhs, field) = (lhs.trim(), field.trim());
        let Some(field) = field.strip_prefix("this.") else { continue };
        let Some(want) = scope.entry.as_ref().and_then(|e| e.get(field)).cloned() else { continue };
        let rows = to_entries(scope.data_pack.as_ref().and_then(|d| d.get(table)));
        let found = rows.into_iter().find(|e| if lhs == "Key" { want == Val::str(&e.key) } else { e.value.get(lhs) == Some(&want) });
        if let Some(found) = found {
            s = s.with_var(var, found.value);
        }
    }

    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack() -> Val {
        Val::map(vec![
            ("title", Val::str("Hello")),
            ("count", Val::Num(3.0)),
            (
                "rows",
                Val::List(Rc::new(vec![
                    Val::map(vec![("key", Val::str("a")), ("n", Val::Num(1.0))]),
                    Val::map(vec![("key", Val::str("b")), ("n", Val::Num(5.0))]),
                ])),
            ),
        ])
    }

    fn scope() -> Scope {
        Scope { data_pack: Some(pack()), ..Default::default() }
    }

    #[test]
    fn values() {
        let s = scope();
        assert_eq!(eval_expr(r#""a" + TableValue.title + "!""#, &s, None), Some(Val::str("aHello!")));
        assert_eq!(eval_expr("TableValue.missing + \"x\"", &s, None), None, "an undecided operand makes the concatenation undecided");
        assert_eq!(eval_expr("ToUpper(TableValue.title)", &s, None), Some(Val::str("HELLO")));
        assert_eq!(eval_expr("TableValue.rows.Size", &s, None), Some(Val::Num(2.0)));
        assert_eq!(eval_expr("TableValue.rows.FirstContext(n > 2).key", &s, None), Some(Val::str("b")));
        assert_eq!(eval_expr("TableValue.rows.Filter(n >= 1).Size", &s, None), Some(Val::Num(2.0)));
        assert_eq!(eval_expr(r#"TableValue.ValueForKey("count")"#, &s, None), Some(Val::Num(3.0)));
        assert_eq!(
            eval_expr(r#"Format("%d of %S (%+d) %%", TableValue.count, TableValue.title, 2)"#, &s, None),
            Some(Val::str("3 of Hello (+2) %"))
        );
        assert_eq!(eval_expr(r#"GetIfElse(TableValue.count > 2, "big", "small")"#, &s, None), Some(Val::str("big")));
        assert_eq!(eval_expr(r#"ToNumber("55")"#, &s, None), Some(Val::Num(55.0)));
        assert_eq!(eval_expr(r#"ToNumber("abc")"#, &s, None), Some(Val::Num(0.0)));
        assert_eq!(
            eval_expr(r#"ToNumber(GetIfElse(Unknown.Thing == 1, "1", "2"))"#, &s, None),
            None,
            "an undecidable GetIfElse is no number"
        );
        let loc = HashMap::from([("greeting".to_owned(), "Hi".to_owned())]);
        assert_eq!(eval_expr(r#"Loc("greeting")"#, &s, Some(&loc)), Some(Val::str("Hi")));
        assert_eq!(eval_expr(r#"(who = "you") => "hey " + who"#, &s, None), Some(Val::str("hey you")));
    }

    #[test]
    fn a_script_object_is_the_panels_own_data() {
        assert_eq!(eval_expr(r#"ScriptObjectContext("any").TableValue.title"#, &scope(), None), Some(Val::str("Hello")));
        assert_eq!(eval_condition(r#"ToNumber(ScriptObjectContext("any").TableValue.ValueForKey("count")) >= 3"#, &scope()), Some(true));
    }

    #[test]
    fn what_no_context_is_known_of_stays_undecided() {
        let s = scope();
        for f in [
            "UnitList.Size > 0",
            "IsValidContext",
            "UnitContext.IsValidContext",
            "IsContextValid(UnitContext)",
            r#"HasValueForKey("x")"#,
            r#"UnitContext.HasValueForKey("x")"#,
            "UnitList.Filter(n > 1).Size == 0",
            "TableValue.rows.Filter(IsVisible).Size == 0",
            "TableValue.rows.FirstContext(IsVisible).IsValidContext",
            "TableValue.title.Size == 0",
            r#"PrefAsBool("x")"#,
            "(x = UnitContext) => IsContextValid(x)",
        ] {
            assert_eq!(eval_condition(f, &s), None, "{f}");
        }

        // What the data says is decided.
        for (f, want) in [
            ("TableValue.rows.Size > 0", true),
            ("TableValue.rows.Filter(n > 9).Size > 0", false),
            ("TableValue.rows.FirstContext(n > 9).IsValidContext", false),
            ("TableValue.rows.FirstContext(n > 2).IsValidContext", true),
            (r#"TableValue.HasValueForKey("nope")"#, false),
            ("IsContextValid(nil)", false),
        ] {
            assert_eq!(eval_condition(f, &s), Some(want), "{f}");
        }

        let row = Scope { entry: Some(Val::map(vec![("x", Val::Num(1.0))])), ..s };
        assert_eq!(eval_condition("IsValidContext", &row), Some(true));
        assert_eq!(eval_condition(r#"HasValueForKey("x")"#, &row), Some(true));
        assert_eq!(eval_condition(r#"HasValueForKey("y")"#, &row), Some(false));
    }

    #[test]
    fn formats() {
        let s = scope();
        let f = |e: &str| eval_expr(e, &s, None).map(|v| v.to_text());
        assert_eq!(f(r#"Format("%+.1f", 2.25 + 0.5)"#).as_deref(), Some("+2.8"));
        assert_eq!(f(r#"Format("%+.1f / %.2f", -2, TableValue.count)"#).as_deref(), Some("-2.0 / 3.00"));
        assert_eq!(f(r#"Format("%d%", TableValue.count)"#).as_deref(), Some("3%"));
        assert_eq!(f(r#"Format("50% of %d", TableValue.count)"#).as_deref(), Some("50% of 3"));
        assert_eq!(f(r#"Format("for %d seconds", RoundFloat(Duration))"#), None, "not a sentence without its number");
        assert_eq!(f(r#"Format("%s")"#), None);
        assert_eq!(f(r#"Format("%T", TableValue.count)"#), None, "a directive it does not know");
    }

    #[test]
    fn an_undecided_condition_picks_no_branch() {
        let s = scope();
        assert_eq!(eval_expr(r#"GetIfElse(Unknown.Thing, "a", "b")"#, &s, None), None);
        assert_eq!(eval_expr(r#"GetIf(Unknown.Thing, "a")"#, &s, None), None);
        assert_eq!(eval_expr(r#"GetIf(TableValue.count > 5, "a")"#, &s, None), Some(Val::str("")));
    }

    #[test]
    fn numbers_add_up() {
        let s = scope();
        assert_eq!(eval_expr("TableValue.count + 1", &s, None), Some(Val::Num(4.0)));
        assert_eq!(eval_condition("4 == TableValue.count + 1", &s), Some(true));
        assert_eq!(eval_expr(r#""x" + TableValue.count"#, &s, None), Some(Val::str("x3")));
    }

    #[test]
    fn a_deeply_nested_expression_is_undecided() {
        let nested = |n: usize| format!("{}TableValue.title{}", "ToUpper(".repeat(n), ")".repeat(n));
        assert_eq!(eval_expr(&nested(7), &scope(), None), Some(Val::str("HELLO")));
        assert_eq!(eval_expr(&nested(20_000), &scope(), None), None);
        assert_eq!(eval_condition(&format!("IsValidContext{}", ".IsValidContext".repeat(20_000)), &scope()), None);
        assert_eq!(eval_expr(&"(a = 1) => ".repeat(2_000), &scope(), None), None);
        assert_eq!(eval_condition(&format!("{}1{}", "TableValue.rows.Filter(".repeat(20_000), ")".repeat(20_000)), &scope()), None);
    }

    #[test]
    fn three_valued_conditions() {
        let s = scope();
        assert_eq!(eval_condition("TableValue.count == 3 && TableValue.title == \"Hello\"", &s), Some(true));
        assert_eq!(eval_condition("Unknown.Thing == 1 && TableValue.count == 4", &s), Some(false), "false decides an AND");
        assert_eq!(eval_condition("Unknown.Thing == 1 && TableValue.count == 3", &s), None);
        assert_eq!(eval_condition("Unknown.Thing == 1 || TableValue.count == 3", &s), Some(true), "true decides an OR");
        assert_eq!(eval_condition("(TableValue.count > 5) || (TableValue.count < 1)", &s), Some(false));
        assert_eq!(eval_condition("TableValue.title.IsValidContext", &s), Some(true));
    }

    #[test]
    fn callbacks() {
        let s = Scope {
            vars: Rc::new(HashMap::from([("PlayersFaction".to_owned(), Val::map(vec![("Key", Val::str("3k_main_faction_cao_cao"))]))])),
            ..scope()
        };
        let vis = |f: &str| vec![Callback { id: "ContextVisibilitySetter".into(), func: Some(f.into()), ..Default::default() }];
        assert_eq!(script_visibility(&vis(r#"PlayersFaction.Key == "3k_main_faction_cao_cao""#), None, &s), Some(true));
        assert_eq!(script_visibility(&vis(r#"PlayersFaction.Key == "x""#), None, &s), Some(false));
        assert_eq!(script_visibility(&vis("CampaignRoot.Whatever"), None, &s), None, "undecided: the static flag stands");

        let states = vec![Callback {
            id: "ContextStateSetterConditional".into(),
            properties: vec![
                ("event0".into(), "x".into()),
                ("0.selected".into(), "TableValue.count > 5".into()),
                ("fallback_state".into(), "plain".into()),
            ],
            ..Default::default()
        }];
        assert_eq!(conditional_state_name(&states, &s), Some("plain".into()));

        let props =
            vec![Callback { id: "ContextPropagator".into(), func: Some("GovermentPostForKey(self.Id)".into()), ..Default::default() }];
        let p = propagate(&props, Some("3k_main_court_offices_prime_minister"), &s);
        assert_eq!(p.vars.get("__postKey"), Some(&Val::str("3k_main_court_offices_prime_minister")));
        assert_eq!(eval_expr("self.Id", &p, None), Some(Val::str("3k_main_court_offices_prime_minister")));
    }

    #[test]
    fn a_propagated_row_is_the_one_of_its_key() {
        let cb = |f: &str| vec![Callback { id: "ContextPropagator".into(), func: Some(f.into()), ..Default::default() }];
        let row = Scope { entry: Some(Val::map(vec![("of", Val::str("b"))])), ..scope() };
        let n = |s: &Scope| eval_expr("Row.n", s, None);
        assert_eq!(n(&propagate(&cb("Row: TableValue.rows.FirstContext(key == this.of)"), None, &row)), Some(Val::Num(5.0)));
        assert_eq!(n(&propagate(&cb("Row: TableValue.rows.FirstContext(Key == this.of)"), None, &row)), None, "no row has the index b");

        // Neither the row nor the table's have such a field: no row, not the first.
        assert_eq!(n(&propagate(&cb("Row: TableValue.rows.FirstContext(nope == this.nope)"), None, &row)), None);
    }

    #[test]
    fn inline_tokens() {
        let s = scope();
        assert_eq!(
            resolve_inline_tokens("COMPLETE: {{CcoScriptObject:TableValue.count}}/8 {{tt:x}}{{tr:k}}", &s, None),
            "COMPLETE: 3/8 {{tr:k}}"
        );
    }
}
