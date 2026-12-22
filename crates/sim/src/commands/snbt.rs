//! NBT as text, as commands read it: `SnbtGrammar` and `SnbtOperations`, and `compareNbt`.
//!
//! Like the grammar, every piece may have whitespace before it, a piece that does not match gives
//! its text back, and the error told is the one that came furthest.

use super::reader::{CommandError, ErrorKind, Parsed, Reader};
use rdk_core::nbt::Nbt;
use std::collections::HashMap;

/// How deep the values may lie; the game runs out of stack instead.
const DEEPEST: usize = 512;

/// `NbtTagArgument.parse`: any value.
pub(crate) fn read_tag(r: &mut Reader) -> Parsed<Nbt> {
    let mut p = Parser { r: r.clone(), error: None, depth: 0 };
    let value = p.literal();
    match value {
        Some(v) => {
            r.cursor = p.r.cursor;
            Ok(v)
        }
        None => Err(p.error.unwrap_or_else(|| r.error("snbt.parser.expected_unquoted_string"))),
    }
}

/// `TagParser.parseCompoundAsArgument`.
pub(crate) fn read_compound(r: &mut Reader) -> Parsed<Nbt> {
    match read_tag(r)? {
        tag @ Nbt::Compound(_) => Ok(tag),
        _ => Err(r.error("argument.nbt.expected.compound")),
    }
}

/// `NbtUtils.compareNbt(want, have, true)`: a list has at least as many items as the wanted one
/// and one like each of them.
pub(crate) fn matches(want: &Nbt, have: &Nbt) -> bool {
    match (want, have) {
        (Nbt::Compound(w), Nbt::Compound(h)) => w.iter().all(|(k, v)| h.get(k).is_some_and(|hv| matches(v, hv))),
        (Nbt::List(w), Nbt::List(h)) if w.is_empty() => h.is_empty(),
        (Nbt::List(w), Nbt::List(h)) => h.len() >= w.len() && w.iter().all(|x| h.iter().any(|y| matches(x, y))),
        _ => want == have,
    }
}

/// The text `Float.toString` and `Double.toString` give.
fn java_float(plain: String, scientific: String, size: f64) -> String {
    if size == 0.0 || (1.0e-3..1.0e7).contains(&size.abs()) || !size.is_finite() {
        return if plain.contains('.') || !size.is_finite() { plain } else { plain + ".0" };
    }
    let (digits, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let point = if digits.contains('.') { "" } else { ".0" };
    format!("{digits}{point}E{exponent}")
}

/// `PrimitiveTag.toString`, and a string's own text; `None` for a list, an array or a compound.
pub(crate) fn primitive_text(v: &Nbt) -> Option<String> {
    Some(match v {
        Nbt::String(s) => s.clone(),
        Nbt::Byte(n) => format!("{n}b"),
        Nbt::Short(n) => format!("{n}s"),
        Nbt::Int(n) => n.to_string(),
        Nbt::Long(n) => format!("{n}L"),
        Nbt::Float(n) => java_float(n.to_string(), format!("{n:e}"), *n as f64) + "f",
        Nbt::Double(n) => java_float(n.to_string(), format!("{n:e}"), *n) + "d",
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Suffix {
    Byte,
    Short,
    Int,
    Long,
}

/// `IntegerLiteral`: the sign, the base, the digits and what the suffix says.
struct Integer {
    minus: bool,
    radix: u32,
    digits: String,
    signed: Option<bool>,
    kind: Option<Suffix>,
}

struct Parser {
    r: Reader,
    error: Option<CommandError>,
    depth: usize,
}

impl Parser {
    /// Remembers an error if none came further; at one place, what was expected says the least.
    fn fail<T>(&mut self, message: &str) -> Option<T> {
        self.fail_with(self.r.error(message))
    }

    fn fail_with<T>(&mut self, e: CommandError) -> Option<T> {
        let better = |old: &CommandError| {
            old.cursor < e.cursor || old.cursor == e.cursor && old.message.starts_with("parsing.expected")
        };
        if self.error.as_ref().is_none_or(better) {
            self.error = Some(e);
        }
        None
    }

    /// Runs `f`, giving the text back if it does not match.
    fn try_to<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let start = self.r.cursor;
        let out = f(self);
        if out.is_none() {
            self.r.cursor = start;
        }
        out
    }

    /// The next character that is not whitespace, not taken.
    fn next(&self) -> Option<char> {
        let mut r = self.r.clone();
        r.skip_whitespace();
        r.peek()
    }

    /// `StringReaderTerms.characters`.
    fn one_of(&mut self, wanted: &str) -> Option<char> {
        let found = self.next().filter(|&c| wanted.contains(c));
        match found {
            Some(c) => {
                self.r.skip_whitespace();
                self.r.skip();
                Some(c)
            }
            None => self.fail(&format!("parsing.expected: {wanted}")),
        }
    }

    fn literal(&mut self) -> Option<Nbt> {
        if self.depth >= DEEPEST {
            return self.fail("arguments.nbtpath.too_deep");
        }
        self.depth += 1;
        let out = match self.next() {
            Some('"' | '\'') => self.quoted().map(Nbt::String),
            Some('{') => self.compound(),
            Some('[') => self.list(),
            Some('+' | '-' | '.' | '0'..='9') => match self.try_to(Self::float) {
                Some(v) => Some(v),
                None => self.try_to(|p| {
                    let n = p.integer()?;
                    let kind = n.kind.unwrap_or(Suffix::Int);
                    p.number(&n, kind)
                }),
            },
            _ => self.unquoted_or_builtin(),
        };
        self.depth -= 1;
        out
    }

    /// `NumberRunParseRule`: digits and underscores, which stand only between digits.
    fn digits(&mut self, radix: u32) -> Option<String> {
        self.try_to(|p| {
            p.r.skip_whitespace();
            let run = p.r.read_while(|c| c == '_' || c.is_digit(radix));
            if run.is_empty() {
                return p.fail(match radix {
                    2 => "snbt.parser.expected_binary_numeral",
                    16 => "snbt.parser.expected_hex_numeral",
                    _ => "snbt.parser.expected_decimal_numeral",
                });
            }
            if run.starts_with('_') || run.ends_with('_') {
                return p.fail("snbt.parser.underscore_not_allowed");
            }
            Some(run.replace('_', ""))
        })
    }

    /// `sign`, which may be missing: whether it is a minus.
    fn sign(&mut self) -> bool {
        self.try_to(|p| p.one_of("+-")) == Some('-')
    }

    /// `float_literal`: a point, an exponent or a suffix makes a number one.
    fn float(&mut self) -> Option<Nbt> {
        let minus = self.sign();
        let mut text = String::from(if minus { "-" } else { "" });
        let whole = self.digits(10);
        text += whole.as_deref().unwrap_or("0");
        let mut told = false;
        if self.try_to(|p| p.one_of(".")).is_some() {
            told = true;
            let fraction = self.digits(10);
            if whole.is_none() && fraction.is_none() {
                return None;
            }
            text = format!("{text}.{}", fraction.as_deref().unwrap_or("0"));
        } else {
            whole.as_ref()?;
        }
        let exponent = self.try_to(|p| {
            p.one_of("eE")?;
            let minus = p.sign();
            Some(format!("e{}{}", if minus { "-" } else { "" }, p.digits(10)?))
        });
        told |= exponent.is_some();
        text += exponent.as_deref().unwrap_or("");
        let suffix = self.try_to(|p| p.one_of("fFdD"));
        if !told && suffix.is_none() {
            return None;
        }
        let value = if matches!(suffix, Some('f' | 'F')) {
            text.parse().ok().filter(|f: &f32| f.is_finite()).map(rdk_core::nbt::float)
        } else {
            text.parse().ok().filter(|f: &f64| f.is_finite()).map(rdk_core::nbt::double)
        };
        value.or_else(|| self.fail("snbt.parser.infinity_not_allowed"))
    }

    /// `integer_literal`.
    fn integer(&mut self) -> Option<Integer> {
        let minus = self.sign();
        let mut radix = 10;
        let digits = if self.try_to(|p| p.one_of("0")).is_some() {
            if self.try_to(|p| p.one_of("xX")).is_some() {
                radix = 16;
                self.digits(16)?
            } else if let Some(bits) = self.try_to(|p| {
                p.one_of("bB")?;
                p.digits(2)
            }) {
                radix = 2;
                bits
            } else if self.digits(10).is_some() {
                return self.fail("snbt.parser.leading_zero_not_allowed");
            } else {
                "0".to_string()
            }
        } else {
            self.digits(10)?
        };
        let kind = |c: char| match c {
            'b' | 'B' => Suffix::Byte,
            's' | 'S' => Suffix::Short,
            'i' | 'I' => Suffix::Int,
            _ => Suffix::Long,
        };
        // `integer_suffix`: whether it is signed, then the type; or the type alone.
        let both = self.try_to(|p| {
            let signed = p.one_of("uUsS")?;
            Some((Some(matches!(signed, 's' | 'S')), kind(p.one_of("bBsSiIlL")?)))
        });
        let suffix = both.or_else(|| self.try_to(|p| Some((None, kind(p.one_of("bBsSiIlL")?)))));
        let (signed, kind) = suffix.map_or((None, None), |(s, k)| (s, Some(k)));
        Some(Integer { minus, radix, digits, signed, kind })
    }

    /// `IntegerLiteral.create`: hexadecimal and binary numbers are unsigned unless they say so.
    fn number(&mut self, n: &Integer, kind: Suffix) -> Option<Nbt> {
        let signed = n.signed.unwrap_or(n.radix == 10);
        if !signed && n.minus {
            return self.fail("snbt.parser.expected_non_negative_number");
        }
        let text = format!("{}{}", if n.minus { "-" } else { "" }, n.digits);
        let bits = match kind {
            Suffix::Byte => 8,
            Suffix::Short => 16,
            Suffix::Int => 32,
            Suffix::Long => 64,
        };
        let limits = if signed { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) } else { (0, (1i128 << bits) - 1) };
        match i128::from_str_radix(&text, n.radix).ok().filter(|v| (limits.0..=limits.1).contains(v)) {
            Some(v) => Some(match kind {
                Suffix::Byte => Nbt::Byte(v as i8),
                Suffix::Short => Nbt::Short(v as i16),
                Suffix::Int => Nbt::Int(v as i32),
                Suffix::Long => Nbt::Long(v as i64),
            }),
            None => self.fail(&format!("snbt.parser.number_parse_failure: {text}")),
        }
    }

    /// `quoted_string_literal`.
    fn quoted(&mut self) -> Option<String> {
        let quote = self.one_of("\"'")?;
        let mut out = String::new();
        loop {
            let Some(c) = self.r.peek() else {
                return self.fail(&format!("parsing.expected: {quote}"));
            };
            self.r.skip();
            match c {
                '\\' => out.push(self.escape()?),
                c if c == quote => return Some(out),
                c => out.push(c),
            }
        }
    }

    /// `string_escape_sequence`.
    fn escape(&mut self) -> Option<char> {
        let c = self.one_of("bstnfr\\'\"xuUN")?;
        let size = match c {
            'b' => return Some('\u{8}'),
            's' => return Some(' '),
            't' => return Some('\t'),
            'n' => return Some('\n'),
            'f' => return Some('\u{c}'),
            'r' => return Some('\r'),
            'x' => 2,
            'u' => 4,
            'U' => 8,
            'N' => {
                let e = CommandError {
                    kind: ErrorKind::Unsupported,
                    ..self.r.error("the simulator does not know characters by name")
                };
                return self.fail_with(e);
            }
            c => return Some(c),
        };
        let hex: String = (0..size).map_while(|k| self.r.peek_at(k)).take_while(char::is_ascii_hexdigit).collect();
        if hex.len() < size {
            return self.fail(&format!("snbt.parser.expected_hex_escape: {size}"));
        }
        self.r.cursor += size;
        let c = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
        c.or_else(|| self.fail(&format!("snbt.parser.invalid_codepoint: U+{hex:0>8}")))
    }

    fn unquoted(&mut self) -> Option<String> {
        self.r.skip_whitespace();
        let text = self.r.read_unquoted();
        if text.is_empty() { self.fail("snbt.parser.expected_unquoted_string") } else { Some(text) }
    }

    /// `unquoted_string_or_builtin`: a string, `true`, `false`, `bool(..)` or `uuid(..)`.
    fn unquoted_or_builtin(&mut self) -> Option<Nbt> {
        let text = self.unquoted()?;
        let arguments = self.try_to(|p| {
            p.one_of("(")?;
            p.entries(')', |p| p.literal())
        });
        let Some(arguments) = arguments else {
            return Some(match text.to_ascii_lowercase().as_str() {
                "true" => Nbt::Byte(1),
                "false" => Nbt::Byte(0),
                _ => Nbt::String(text),
            });
        };
        match (text.as_str(), &arguments[..]) {
            ("bool", [v]) => match crate::load::number(v) {
                Some(n) => Some(Nbt::Byte((n != 0.0) as i8)),
                None => self.fail("snbt.parser.expected_number_or_boolean"),
            },
            ("uuid", [v]) => {
                let uuid = if let Nbt::String(s) = v { super::selector::parse_uuid(s) } else { None };
                match uuid {
                    Some(n) => {
                        let ints = (0..4).rev().map(|k| (n >> (32 * k)) as i32).collect();
                        Some(Nbt::IntArray(rdk_core::nbt::IntArray::new(ints)))
                    }
                    None => self.fail("snbt.parser.expected_string_uuid"),
                }
            }
            _ => self.fail(&format!("snbt.parser.no_such_operation: {text}/{}", arguments.len())),
        }
    }

    /// `repeatedWithTrailingSeparator` and the bracket after it.
    fn entries<T>(&mut self, close: char, read: impl Fn(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut out = Vec::new();
        let close = close.to_string();
        loop {
            if self.try_to(|p| p.one_of(&close)).is_some() {
                return Some(out);
            }
            out.push(read(self)?);
            if self.try_to(|p| p.one_of(",")).is_none() {
                self.one_of(&close)?;
                return Some(out);
            }
        }
    }

    /// `map_literal`: the last of two entries with one key is kept.
    fn compound(&mut self) -> Option<Nbt> {
        self.one_of("{")?;
        let entries = self.entries('}', |p| {
            let key = if matches!(p.next(), Some('"' | '\'')) { p.quoted()? } else { p.unquoted()? };
            p.one_of(":")?;
            let value = p.literal()?;
            if key.is_empty() { p.fail("snbt.parser.empty_key") } else { Some((key, value)) }
        })?;
        Some(Nbt::Compound(entries.into_iter().collect::<HashMap<_, _>>()))
    }

    /// `list_literal`: a list, or an array after `B;`, `I;` or `L;`.
    fn list(&mut self) -> Option<Nbt> {
        self.one_of("[")?;
        let kind = self.try_to(|p| {
            let kind = p.one_of("BIL")?;
            p.one_of(";")?;
            Some(kind)
        });
        let Some(kind) = kind else { return self.entries(']', |p| p.literal()).map(Nbt::List) };
        // An array takes the smaller types too, except that bytes stand only among bytes.
        let (own, allowed): (Suffix, &[Suffix]) = match kind {
            'B' => (Suffix::Byte, &[Suffix::Byte]),
            'I' => (Suffix::Int, &[Suffix::Byte, Suffix::Short, Suffix::Int]),
            _ => (Suffix::Long, &[Suffix::Byte, Suffix::Short, Suffix::Int, Suffix::Long]),
        };
        let values = self.entries(']', |p| {
            let n = p.integer()?;
            let kind = n.kind.unwrap_or(own);
            if !allowed.contains(&kind) {
                return p.fail("snbt.parser.invalid_array_element_type");
            }
            Some(match p.number(&n, kind)? {
                Nbt::Byte(v) => v as i64,
                Nbt::Short(v) => v as i64,
                Nbt::Int(v) => v as i64,
                Nbt::Long(v) => v,
                _ => 0,
            })
        })?;
        Some(match own {
            Suffix::Byte => Nbt::ByteArray(fastnbt::ByteArray::new(values.iter().map(|&n| n as i8).collect())),
            Suffix::Int => Nbt::IntArray(fastnbt::IntArray::new(values.iter().map(|&n| n as i32).collect())),
            _ => Nbt::LongArray(fastnbt::LongArray::new(values)),
        })
    }
}
