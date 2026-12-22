//! Text components as the JSON text old versions kept them in: `LenientJsonParser`,
//! `GsonHelper.toStableString` and `LegacyComponentDataFixUtils`.

use super::tag::{EMPTY_TEXT, elements, map, number, s, whole};
use rdk_core::nbt::Nbt;
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Json {
    Null,
    Bool(bool),
    /// A number keeps its spelling, as Gson's `LazilyParsedNumber` does.
    Number(String),
    Text(String),
    List(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

/// `LenientJsonParser.parse`: JSON with single quotes, bare words, comments and `;` and `=` as
/// separators allowed. `None` is a syntax error.
pub(super) fn lenient(text: &str) -> Option<Json> {
    let mut p = Parser { s: text.chars().collect(), i: 0, strict: false };
    p.space()?;
    if p.i == p.s.len() {
        return Some(Json::Null);
    }
    p.document()
}

/// Whether `StrictJsonParser` accepts the text.
pub(super) fn is_strict(text: &str) -> bool {
    Parser { s: text.chars().collect(), i: 0, strict: true }.document().is_some()
}

struct Parser {
    s: Vec<char>,
    i: usize,
    strict: bool,
}

impl Parser {
    fn document(&mut self) -> Option<Json> {
        let v = self.value(0)?;
        self.space()?;
        (self.i == self.s.len()).then_some(v)
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn space(&mut self) -> Option<()> {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\n' | '\r') => self.i += 1,
                Some('#') if !self.strict => self.line(),
                Some('/') if !self.strict => match self.s.get(self.i + 1) {
                    Some('/') => self.line(),
                    Some('*') => {
                        self.i += 2;
                        while self.s.get(self.i..self.i + 2)? != ['*', '/'] {
                            self.i += 1;
                        }
                        self.i += 2;
                    }
                    _ => return None,
                },
                _ => return Some(()),
            }
        }
    }

    fn line(&mut self) {
        while self.peek().is_some_and(|c| c != '\n' && c != '\r') {
            self.i += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        // JsonReader's default nesting limit.
        if depth > 255 {
            return None;
        }
        self.space()?;
        match self.peek()? {
            '{' => {
                self.i += 1;
                let mut out = BTreeMap::new();
                self.space()?;
                if self.peek()? == '}' {
                    self.i += 1;
                    return Some(Json::Object(out));
                }
                loop {
                    self.space()?;
                    let key = match self.peek()? {
                        q @ '"' => self.quoted(q)?,
                        q @ '\'' if !self.strict => self.quoted(q)?,
                        _ if self.strict => return None,
                        _ => self.word()?,
                    };
                    self.space()?;
                    match self.peek()? {
                        ':' => self.i += 1,
                        '=' if !self.strict => {
                            self.i += 1;
                            if self.peek() == Some('>') {
                                self.i += 1;
                            }
                        }
                        _ => return None,
                    }
                    let v = self.value(depth + 1)?;
                    out.insert(key, v);
                    self.space()?;
                    match self.peek()? {
                        '}' => {
                            self.i += 1;
                            return Some(Json::Object(out));
                        }
                        ',' => self.i += 1,
                        ';' if !self.strict => self.i += 1,
                        _ => return None,
                    }
                }
            }
            '[' => {
                self.i += 1;
                let mut out = Vec::new();
                loop {
                    self.space()?;
                    match self.peek()? {
                        ']' if out.is_empty() => {
                            self.i += 1;
                            return Some(Json::List(out));
                        }
                        ']' | ',' | ';' if !self.strict => out.push(Json::Null),
                        _ => out.push(self.value(depth + 1)?),
                    }
                    self.space()?;
                    match self.peek()? {
                        ']' => {
                            self.i += 1;
                            return Some(Json::List(out));
                        }
                        ',' => self.i += 1,
                        ';' if !self.strict => self.i += 1,
                        _ => return None,
                    }
                }
            }
            q @ '"' => self.quoted(q).map(Json::Text),
            q @ '\'' if !self.strict => self.quoted(q).map(Json::Text),
            _ => {
                let w = self.word()?;
                let lower = w.to_ascii_lowercase();
                let known = if self.strict { w.as_str() } else { lower.as_str() };
                match known {
                    "true" => Some(Json::Bool(true)),
                    "false" => Some(Json::Bool(false)),
                    "null" => Some(Json::Null),
                    _ if is_number(&w) => Some(Json::Number(w)),
                    _ if self.strict => None,
                    _ => Some(Json::Text(w)),
                }
            }
        }
    }

    fn word(&mut self) -> Option<String> {
        let from = self.i;
        while self.peek().is_some_and(|c| !"/\\;#={}[]:, \t\r\n\u{c}".contains(c)) {
            self.i += 1;
        }
        (self.i > from).then(|| self.s[from..self.i].iter().collect())
    }

    fn quoted(&mut self, quote: char) -> Option<String> {
        self.i += 1;
        let mut units: Vec<u16> = Vec::new();
        loop {
            let c = self.peek()?;
            self.i += 1;
            if c == quote {
                return Some(String::from_utf16_lossy(&units));
            }
            if self.strict && (c as u32) < 32 {
                return None;
            }
            let c = if c != '\\' {
                c
            } else {
                let e = self.peek()?;
                self.i += 1;
                match e {
                    'u' => {
                        let hex: String = self.s.get(self.i..self.i + 4)?.iter().collect();
                        units.push(u16::from_str_radix(&hex, 16).ok()?);
                        self.i += 4;
                        continue;
                    }
                    't' => '\t',
                    'b' => '\u{8}',
                    'n' => '\n',
                    'r' => '\r',
                    'f' => '\u{c}',
                    '"' | '\\' | '/' => e,
                    '\'' | '\n' if !self.strict => e,
                    _ => return None,
                }
            };
            units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        }
    }
}

fn is_number(w: &str) -> bool {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let t = w.strip_prefix('-').unwrap_or(w);
    let (mantissa, exponent) = match t.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e.strip_prefix(['+', '-']).unwrap_or(e))),
        None => (t, None),
    };
    let (int, fraction) = match mantissa.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (mantissa, None),
    };
    digits(int) && (int == "0" || !int.starts_with('0')) && fraction.is_none_or(digits) && exponent.is_none_or(digits)
}

/// `GsonHelper.toStableString`: the JSON with its keys sorted.
pub(super) fn stable(v: &Json) -> String {
    let mut out = String::new();
    write(&mut out, v);
    out
}

fn write(out: &mut String, v: &Json) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => _ = write!(out, "{b}"),
        Json::Number(n) => out.push_str(n),
        Json::Text(t) => quote(out, t),
        Json::List(l) => {
            out.push('[');
            for (i, e) in l.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(out, e);
            }
            out.push(']');
        }
        Json::Object(m) => {
            out.push('{');
            // A JsonWriter leaves out a name whose value is null only when told to; it is not here.
            for (i, (k, e)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                quote(out, k);
                out.push(':');
                write(out, e);
            }
            out.push('}');
        }
    }
}

fn quote(out: &mut String, t: &str) {
    out.push('"');
    for c in t.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 32 || c == '\u{2028}' || c == '\u{2029}' => _ = write!(out, "\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `LegacyComponentDataFixUtils.createTextComponentJson`.
pub(super) fn plain(text: &str) -> String {
    let mut out = String::from("{\"text\":");
    quote(&mut out, text);
    out.push('}');
    out
}

/// `LegacyComponentDataFixUtils.createTranslatableComponentJson`.
pub(super) fn translatable(key: &str) -> String {
    let mut out = String::from("{\"translate\":");
    quote(&mut out, key);
    out.push('}');
    out
}

/// `LegacyComponentDataFixUtils.rewriteFromLenient`.
pub(super) fn rewrite_lenient(text: &str) -> String {
    if text.is_empty() || text == "null" {
        return EMPTY_TEXT.into();
    }
    let ends = (text.chars().next().unwrap_or(' '), text.chars().last().unwrap_or(' '));
    if matches!(ends, ('"', '"') | ('{', '}') | ('[', ']')) {
        match lenient(text) {
            Some(Json::Text(t) | Json::Number(t)) => return plain(&t),
            Some(Json::Bool(b)) => return plain(&b.to_string()),
            Some(v) => return stable(&v),
            None => {}
        }
    }
    plain(text)
}

/// `LegacyComponentDataFixUtils.extractTranslationString`.
pub(super) fn translation(component: &str) -> Option<String> {
    let Json::Object(m) = lenient(component)? else { return None };
    match m.get("translate")? {
        Json::Text(t) | Json::Number(t) => Some(t.clone()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `UnflattenTextComponentFix.unflattenJson`: the component as NBT, or the text itself when it is
/// not JSON.
pub(super) fn unflatten(text: &str) -> Nbt {
    lenient(text).and_then(to_nbt).unwrap_or_else(|| s(text))
}

/// `JsonOps.convertTo` with `NbtOps`: whole numbers take the narrowest type that holds them.
fn to_nbt(v: Json) -> Option<Nbt> {
    Some(match v {
        Json::Null => return None,
        Json::Bool(b) => Nbt::Byte(b as i8),
        Json::Text(t) => s(t),
        Json::Number(n) => {
            let d: f64 = n.parse().ok()?;
            let whole = n.parse::<i64>().ok().or_else(|| (d.fract() == 0.0 && d.abs() < 9e15).then_some(d as i64));
            match whole {
                Some(l) if l as i8 as i64 == l => Nbt::Byte(l as i8),
                Some(l) if l as i16 as i64 == l => Nbt::Short(l as i16),
                Some(l) if l as i32 as i64 == l => Nbt::Int(l as i32),
                Some(l) => Nbt::Long(l),
                None if d as f32 as f64 == d => Nbt::Float(d as f32),
                None => Nbt::Double(d),
            }
        }
        Json::List(l) => {
            let l: Vec<Nbt> = l.into_iter().filter_map(to_nbt).collect();
            let kind = |v: &Nbt| std::mem::discriminant(v);
            let mixed = l.iter().any(|v| kind(v) != kind(&l[0]));
            // A saved list holds one type, so mixed elements go into compounds under an empty key.
            let wrap = |v: Nbt| match v {
                v @ Nbt::Compound(_) => v,
                v => map([("", v)]),
            };
            Nbt::List(if mixed { l.into_iter().map(wrap).collect() } else { l })
        }
        Json::Object(m) => Nbt::Compound(m.into_iter().filter_map(|(k, v)| Some((k, to_nbt(v)?))).collect()),
    })
}

/// `Dynamic.convert` from `NbtOps` to `JsonOps`.
pub(super) fn from_nbt(v: &Nbt) -> Json {
    match v {
        Nbt::Compound(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), from_nbt(v))).collect()),
        Nbt::String(t) => Json::Text(t.clone()),
        v => match (elements(Some(v)), whole(Some(v)), number(Some(v))) {
            (Some(l), ..) => Json::List(l.iter().map(from_nbt).collect()),
            (_, _, Some(d)) if d.fract() != 0.0 => Json::Number(d.to_string()),
            (_, Some(n), _) => Json::Number(n.to_string()),
            _ => Json::Null,
        },
    }
}
