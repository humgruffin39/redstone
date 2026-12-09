use anyhow::{Context, Result};
use std::fmt::Write;
use std::io::Read;

pub use fastnbt::Value as Nbt;

/// Reads NBT that may or may not be gzipped, as schematic files and the game write it.
pub fn read(bytes: &[u8]) -> Result<Nbt> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut raw = Vec::new();
        flate2::read::GzDecoder::new(bytes)
            .read_to_end(&mut raw)
            .context("bad gzip")?;
        return fastnbt::from_bytes(&raw).context("bad NBT");
    }
    fastnbt::from_bytes(bytes).context("bad NBT")
}

/// Writes gzipped NBT.
pub fn write_gzip(value: &Nbt) -> Result<Vec<u8>> {
    use std::io::Write;
    let raw = fastnbt::to_bytes(value)?;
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
                if k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c))
                    && !k.is_empty()
                {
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

/// Looks up a path of compound keys.
pub fn path<'a>(v: &'a Nbt, keys: &[&str]) -> Option<&'a Nbt> {
    keys.iter().try_fold(v, |v, k| match v {
        Nbt::Compound(m) => m.get(*k),
        _ => None,
    })
}
