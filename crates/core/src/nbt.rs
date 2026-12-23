use anyhow::{Context, Result};
use std::fmt::Write;
use std::io::Read;

pub use fastnbt::IntArray;
pub use fastnbt::Value as Nbt;

/// Reads NBT that may or may not be gzipped, as schematic files and the game write it.
pub fn read(bytes: &[u8]) -> Result<Nbt> {
    let mut raw = Vec::new();
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(bytes).read_to_end(&mut raw).context("bad gzip")?;
        &raw
    } else {
        bytes
    };
    let mut value = fastnbt::from_bytes(bytes).context("bad NBT")?;
    unwrap(&mut value);
    Ok(value)
}

/// Whether this compound stands for the element of a list it holds under an empty name.
fn is_wrapper(v: &Nbt) -> bool {
    matches!(v, Nbt::Compound(m) if m.len() == 1 && m.contains_key(""))
}

/// Mirrors `ListTag.addAndUnwrap`, throughout.
fn unwrap(v: &mut Nbt) {
    match v {
        Nbt::Compound(m) => m.values_mut().for_each(unwrap),
        Nbt::List(items) => {
            for item in items {
                if is_wrapper(item)
                    && let Nbt::Compound(m) = item
                    && let Some(held) = m.remove("")
                {
                    *item = held;
                }
                unwrap(item);
            }
        }
        _ => {}
    }
}

/// Mirrors `ListTag.write`, throughout: a list in a file has elements of one type, so one of several
/// types is written as compounds that hold them.
fn wrap(v: &mut Nbt) {
    match v {
        Nbt::Compound(m) => m.values_mut().for_each(wrap),
        Nbt::List(items) => {
            items.iter_mut().for_each(wrap);
            let mixed = items.windows(2).any(|w| std::mem::discriminant(&w[0]) != std::mem::discriminant(&w[1]));
            if !mixed && !matches!(items.first(), Some(Nbt::Compound(_))) {
                return;
            }
            for item in items.iter_mut().filter(|i| !matches!(i, Nbt::Compound(_)) || is_wrapper(i)) {
                let held = std::mem::replace(item, Nbt::Byte(0));
                *item = Nbt::Compound([(String::new(), held)].into());
            }
        }
        _ => {}
    }
}

/// Writes NBT as it is, for `read` or the game.
pub fn write(value: &Nbt) -> Result<Vec<u8>> {
    let mut value = value.clone();
    wrap(&mut value);
    Ok(fastnbt::to_bytes(&value)?)
}

/// Writes gzipped NBT.
pub fn write_gzip(value: &Nbt) -> Result<Vec<u8>> {
    use std::io::Write;
    let raw = write(value)?;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&raw)?;
    Ok(gz.finish()?)
}

/// Prints NBT in the game's text form, keys sorted.
pub fn to_snbt(value: &Nbt) -> String {
    let mut s = String::new();
    snbt(&mut s, value);
    s
}

fn snbt(s: &mut String, v: &Nbt) {
    match v {
        Nbt::Byte(b) => _ = write!(s, "{b}b"),
        Nbt::Short(n) => _ = write!(s, "{n}s"),
        Nbt::Int(n) => _ = write!(s, "{n}"),
        Nbt::Long(n) => _ = write!(s, "{n}L"),
        Nbt::Float(f) => _ = write!(s, "{f}f"),
        Nbt::Double(d) => _ = write!(s, "{d}d"),
        Nbt::String(t) => quote(s, t),
        Nbt::ByteArray(a) => array(s, "B", a.iter().map(|b| format!("{b}b"))),
        Nbt::IntArray(a) => array(s, "I", a.iter().map(|n| n.to_string())),
        Nbt::LongArray(a) => array(s, "L", a.iter().map(|n| format!("{n}L"))),
        Nbt::List(items) => {
            s.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                snbt(s, item);
            }
            s.push(']');
        }
        Nbt::Compound(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            s.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                if k.chars().all(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c)) && !k.is_empty() {
                    s.push_str(k);
                } else {
                    quote(s, k);
                }
                s.push(':');
                snbt(s, &map[k]);
            }
            s.push('}');
        }
    }
}

fn quote(s: &mut String, t: &str) {
    s.push('"');
    for c in t.chars() {
        if matches!(c, '"' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('"');
}

fn array(s: &mut String, tag: &str, items: impl Iterator<Item = String>) {
    s.push('[');
    s.push_str(tag);
    s.push(';');
    s.push_str(&items.collect::<Vec<_>>().join(","));
    s.push(']');
}

/// A float as `FloatTag.valueOf` makes it: negative zero comes out as zero.
pub fn float(v: f32) -> Nbt {
    Nbt::Float(if v == 0.0 { 0.0 } else { v })
}

/// A double as `DoubleTag.valueOf` makes it: negative zero comes out as zero.
pub fn double(v: f64) -> Nbt {
    Nbt::Double(if v == 0.0 { 0.0 } else { v })
}

/// Looks up a path of compound keys.
pub fn path<'a>(v: &'a Nbt, keys: &[&str]) -> Option<&'a Nbt> {
    keys.iter().try_fold(v, |v, k| match v {
        Nbt::Compound(m) => m.get(*k),
        _ => None,
    })
}

/// Reads NBT in the game's text form, as [`to_snbt`] writes it and as commands take it.
pub fn from_snbt(text: &str) -> Result<Nbt> {
    let mut p = Snbt { s: text.as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    anyhow::ensure!(p.i == p.s.len(), "unexpected text after the value at {}", p.i);
    Ok(v)
}

/// Reads one value at the start of `text`, as `TagParser` reads a command's argument, and how
/// many bytes it took.
pub fn snbt_prefix(text: &str) -> Result<(Nbt, usize)> {
    let mut p = Snbt { s: text.as_bytes(), i: 0 };
    let v = p.value()?;
    Ok((v, p.i))
}

/// `NbtUtils.compareNbt(want, have, true)`: every tag of `want` is in `have`; a list has
/// no more items than `have`'s, and each matches one of them.
pub fn subset(want: &Nbt, have: &Nbt) -> bool {
    match (want, have) {
        (Nbt::Compound(w), Nbt::Compound(h)) => w.iter().all(|(k, v)| h.get(k).is_some_and(|hv| subset(v, hv))),
        (Nbt::List(w), Nbt::List(h)) if w.is_empty() => h.is_empty(),
        (Nbt::List(w), Nbt::List(h)) => w.len() <= h.len() && w.iter().all(|x| h.iter().any(|y| subset(x, y))),
        _ => want == have,
    }
}

struct Snbt<'a> {
    s: &'a [u8],
    i: usize,
}

impl Snbt<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: u8) -> Result<()> {
        anyhow::ensure!(self.eat(c), "expected `{}` at {}", c as char, self.i);
        Ok(())
    }

    fn value(&mut self) -> Result<Nbt> {
        match self.peek() {
            Some(b'{') => self.compound(),
            Some(b'[') => self.list(),
            Some(b'"' | b'\'') => Ok(Nbt::String(self.quoted()?)),
            Some(_) => {
                let t = self.bare()?;
                Ok(bare_value(&t))
            }
            None => anyhow::bail!("unexpected end of text"),
        }
    }

    fn compound(&mut self) -> Result<Nbt> {
        self.expect(b'{')?;
        let mut map = std::collections::HashMap::new();
        if !self.eat(b'}') {
            loop {
                let key = if matches!(self.peek(), Some(b'"' | b'\'')) { self.quoted()? } else { self.bare()? };
                self.expect(b':')?;
                map.insert(key, self.value()?);
                if self.eat(b'}') {
                    break;
                }
                self.expect(b',')?;
            }
        }
        Ok(Nbt::Compound(map))
    }

    fn list(&mut self) -> Result<Nbt> {
        self.expect(b'[')?;
        let typed = self.s.get(self.i..self.i + 2).filter(|t| t[1] == b';' && b"BIL".contains(&t[0])).map(|t| t[0]);
        if let Some(t) = typed {
            self.i += 2;
            let mut nums = Vec::new();
            if !self.eat(b']') {
                loop {
                    let n = self.bare()?;
                    let n = n.trim_end_matches(['b', 'B', 'l', 'L']);
                    nums.push(n.parse::<i64>().with_context(|| format!("bad number `{n}` in an array"))?);
                    if self.eat(b']') {
                        break;
                    }
                    self.expect(b',')?;
                }
            }
            return Ok(match t {
                b'B' => Nbt::ByteArray(fastnbt::ByteArray::new(nums.iter().map(|&n| n as i8).collect())),
                b'I' => Nbt::IntArray(fastnbt::IntArray::new(nums.iter().map(|&n| n as i32).collect())),
                _ => Nbt::LongArray(fastnbt::LongArray::new(nums)),
            });
        }
        let mut items = Vec::new();
        if !self.eat(b']') {
            loop {
                items.push(self.value()?);
                if self.eat(b']') {
                    break;
                }
                self.expect(b',')?;
            }
        }
        Ok(Nbt::List(items))
    }

    fn quoted(&mut self) -> Result<String> {
        self.ws();
        let q = self.s[self.i];
        self.i += 1;
        let mut out = Vec::new();
        while let Some(&c) = self.s.get(self.i) {
            self.i += 1;
            if c == b'\\' {
                let Some(&n) = self.s.get(self.i) else { break };
                self.i += 1;
                out.push(n);
            } else if c == q {
                return Ok(String::from_utf8(out)?);
            } else {
                out.push(c);
            }
        }
        anyhow::bail!("a quoted string does not end")
    }

    fn bare(&mut self) -> Result<String> {
        self.ws();
        let start = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || b"_-.+".contains(&self.s[self.i])) {
            self.i += 1;
        }
        anyhow::ensure!(self.i > start, "expected a value at {}", start);
        Ok(String::from_utf8(self.s[start..self.i].to_vec())?)
    }
}

/// An unquoted value: a number with its type suffix, a boolean, or else a string.
fn bare_value(t: &str) -> Nbt {
    match t {
        "true" => return Nbt::Byte(1),
        "false" => return Nbt::Byte(0),
        _ => {}
    }
    let (body, last) = t.split_at(t.len().saturating_sub(1));
    let num = |s: &str| s.parse::<f64>().ok();
    match last {
        "b" | "B" => body.parse().map(Nbt::Byte).ok(),
        "s" | "S" => body.parse().map(Nbt::Short).ok(),
        "l" | "L" => body.parse().map(Nbt::Long).ok(),
        "f" | "F" => num(body).map(|f| float(f as f32)),
        "d" | "D" => num(body).map(double),
        _ if t.parse::<i32>().is_ok() => t.parse().map(Nbt::Int).ok(),
        _ if t.contains('.') || t.contains('e') || t.contains('E') => num(t).map(double),
        _ => None,
    }
    .unwrap_or_else(|| Nbt::String(t.to_string()))
}

/// `NumericTag.longValue`: a fraction is floored.
pub fn long_value(v: &Nbt) -> Option<i64> {
    Some(match v {
        Nbt::Byte(n) => *n as i64,
        Nbt::Short(n) => *n as i64,
        Nbt::Int(n) => *n as i64,
        Nbt::Long(n) => *n,
        Nbt::Float(n) => n.floor() as i64,
        Nbt::Double(n) => n.floor() as i64,
        _ => return None,
    })
}

/// `NumericTag.intValue`: a long is cut to its low bits, a floored fraction held to the range.
pub fn int_value(v: &Nbt) -> Option<i32> {
    match v {
        Nbt::Float(n) => Some(n.floor() as i32),
        Nbt::Double(n) => Some(n.floor() as i32),
        v => long_value(v).map(|n| n as i32),
    }
}

/// `NumericTag.shortValue`, as [`int_value`].
pub fn short_value(v: &Nbt) -> Option<i16> {
    match v {
        Nbt::Float(n) => Some(n.floor() as i16),
        Nbt::Double(n) => Some(n.floor() as i16),
        v => long_value(v).map(|n| n as i16),
    }
}

/// `NumericTag.byteValue`, as [`int_value`].
pub fn byte_value(v: &Nbt) -> Option<i8> {
    match v {
        Nbt::Float(n) => Some(n.floor() as i8),
        Nbt::Double(n) => Some(n.floor() as i8),
        v => long_value(v).map(|n| n as i8),
    }
}

#[cfg(test)]
mod snbt_tests {
    use super::*;

    #[test]
    fn text_nbt_reads_back_what_it_writes() {
        let text = r#"{"minecraft:container":[{item:{count:3,id:"minecraft:stone"},slot:0}],a:1b,b:[I;1,2],c:2.5d,d:'x"y',e:-3L,f:1.5f,g:[]}"#;
        let v = from_snbt(text).unwrap();
        assert_eq!(from_snbt(&to_snbt(&v)).unwrap(), v);
        assert_eq!(path(&v, &["a"]), Some(&Nbt::Byte(1)));
        assert_eq!(path(&v, &["d"]), Some(&Nbt::String("x\"y".into())));
    }

    /// `NbtUtils.compareNbt`: a longer list is never part of a shorter one.
    #[test]
    fn a_list_is_no_part_of_a_shorter_one() {
        let part = |want: &str, have: &str| subset(&from_snbt(want).unwrap(), &from_snbt(have).unwrap());
        assert!(part("[1,2]", "[2,3,1]") && part("[1,1]", "[1,2]") && part("[]", "[]"));
        assert!(!part("[1,1]", "[1]") && !part("[]", "[1]") && !part("[4]", "[1,2]"));
        assert!(!part("{a:[{b:1},{b:1}]}", "{a:[{b:1,c:2}]}"));
    }

    /// `FloatTag.valueOf` and `DoubleTag.valueOf` give one zero for both.
    #[test]
    fn a_tag_holds_no_negative_zero() {
        for tag in [float(-0.0), double(-0.0), from_snbt("-0.0f").unwrap(), from_snbt("-0.0d").unwrap()] {
            let positive = match tag {
                Nbt::Float(v) => v.to_bits() == 0,
                Nbt::Double(v) => v.to_bits() == 0,
                _ => false,
            };
            assert!(positive, "{tag:?}");
        }
        assert_eq!([float(-1.5), double(f64::MIN_POSITIVE)], [Nbt::Float(-1.5), Nbt::Double(f64::MIN_POSITIVE)]);
    }

    /// `DoubleTag.byteValue` is `SignedBytes.saturatedCast((long)Math.floor(value))`, and
    /// `IntTag.byteValue` keeps the low bits.
    #[test]
    fn a_fraction_is_held_to_the_range_and_a_whole_number_is_cut() {
        for (v, byte, short, int) in [
            (Nbt::Double(256.0), 127, 256, 256),
            (Nbt::Float(-200.5), -128, -201, -201),
            (Nbt::Double(65536.0), 127, i16::MAX, 65536),
            (Nbt::Double(-1e10), -128, i16::MIN, i32::MIN),
            (Nbt::Double(0.9), 0, 0, 0),
            (Nbt::Int(65536 + 300), 44, 300, 65836),
            (Nbt::Long(1 << 32), 0, 0, 0),
        ] {
            assert_eq!((byte_value(&v), short_value(&v), int_value(&v)), (Some(byte), Some(short), Some(int)), "{v:?}");
        }
        assert_eq!((long_value(&Nbt::Float(-0.5)), byte_value(&Nbt::String("1".into()))), (Some(-1), None));
    }

    /// The expectation follows `ListTag.write`: `wrapElement` puts an element under an empty name.
    #[test]
    fn a_list_of_several_types_is_written_in_compounds() {
        let texts = from_snbt("{a:[\"null\",{text:\"2\"},{\"\":1}],b:[1,2],c:[[1],[\"x\",2b]]}").unwrap();
        let bytes = write_gzip(&texts).unwrap();
        let mut raw = Vec::new();
        flate2::read::GzDecoder::new(&bytes[..]).read_to_end(&mut raw).unwrap();
        let stored: Nbt = fastnbt::from_bytes(&raw).unwrap();
        assert_eq!(
            to_snbt(&stored),
            "{a:[{\"\":\"null\"},{text:\"2\"},{\"\":{\"\":1}}],b:[1,2],c:[[1],[{\"\":\"x\"},{\"\":2b}]]}"
        );
        assert_eq!(read(&bytes).unwrap(), texts);
    }
}
