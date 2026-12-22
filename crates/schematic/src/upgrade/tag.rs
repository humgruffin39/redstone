//! Reading and changing loosely typed compounds the way the game's `Dynamic` does: a number of any
//! width answers for a number, and what is missing or of another kind counts as absent.

use rdk_core::nbt::{IntArray, Nbt};
use std::collections::HashMap;

pub(super) type Map = HashMap<String, Nbt>;

pub(super) const EMPTY_TEXT: &str = r#"{"text":""}"#;

pub(super) fn s(text: impl Into<String>) -> Nbt {
    Nbt::String(text.into())
}

pub(super) fn flag(on: bool) -> Nbt {
    Nbt::Byte(on as i8)
}

pub(super) fn map<const N: usize>(pairs: [(&str, Nbt); N]) -> Nbt {
    Nbt::Compound(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub(super) fn ints(values: &[i32]) -> Nbt {
    Nbt::IntArray(IntArray::new(values.to_vec()))
}

/// `NamespacedSchema.ensureNamespaced`, which leaves alone what is not an id.
pub(super) fn namespaced(id: &str) -> String {
    let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-./".contains(c);
    match id.split_once(':') {
        Some(("", path)) if path.chars().all(word) => format!("minecraft:{path}"),
        None if id.chars().all(word) => format!("minecraft:{id}"),
        _ => id.to_string(),
    }
}

/// An id without the game's own namespace.
pub(super) fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

pub(super) fn number(v: Option<&Nbt>) -> Option<f64> {
    Some(match v? {
        Nbt::Byte(n) => *n as f64,
        Nbt::Short(n) => *n as f64,
        Nbt::Int(n) => *n as f64,
        Nbt::Long(n) => *n as f64,
        Nbt::Float(n) => *n as f64,
        Nbt::Double(n) => *n,
        _ => return None,
    })
}

pub(super) fn whole(v: Option<&Nbt>) -> Option<i64> {
    match v? {
        Nbt::Long(n) => Some(*n),
        other => number(Some(other)).map(|n| n as i64),
    }
}

pub(super) fn text(v: Option<&Nbt>) -> Option<&str> {
    match v? {
        Nbt::String(t) => Some(t),
        _ => None,
    }
}

/// The elements of a list or an array.
pub(super) fn elements(v: Option<&Nbt>) -> Option<Vec<Nbt>> {
    Some(match v? {
        Nbt::List(l) => l.clone(),
        Nbt::ByteArray(a) => a.iter().map(|n| Nbt::Byte(*n)).collect(),
        Nbt::IntArray(a) => a.iter().map(|n| Nbt::Int(*n)).collect(),
        Nbt::LongArray(a) => a.iter().map(|n| Nbt::Long(*n)).collect(),
        _ => return None,
    })
}

/// Compound access with the defaults `Dynamic` gives.
pub(super) trait Tag {
    fn int(&self, key: &str, or: i32) -> i32;
    fn long(&self, key: &str) -> i64;
    fn yes(&self, key: &str) -> bool;
    fn text(&self, key: &str) -> Option<&str>;
    fn has_number(&self, key: &str) -> bool;
    fn compound(&self, key: &str) -> Option<&Map>;
    fn compound_mut(&mut self, key: &str) -> Option<&mut Map>;
    fn list_mut(&mut self, key: &str) -> Option<&mut Vec<Nbt>>;
    fn put(&mut self, key: &str, value: Nbt);
    fn rename(&mut self, from: &str, to: &str);
    fn drop_all(&mut self, keys: &[&str]);
    /// Changes every compound in a list.
    fn each(&mut self, key: &str, change: impl FnMut(&mut Map));
}

impl Tag for Map {
    fn int(&self, key: &str, or: i32) -> i32 {
        whole(self.get(key)).map_or(or, |n| n as i32)
    }

    fn long(&self, key: &str) -> i64 {
        whole(self.get(key)).unwrap_or(0)
    }

    fn yes(&self, key: &str) -> bool {
        whole(self.get(key)).is_some_and(|n| n as i8 != 0)
    }

    fn text(&self, key: &str) -> Option<&str> {
        text(self.get(key))
    }

    fn has_number(&self, key: &str) -> bool {
        number(self.get(key)).is_some()
    }

    fn compound(&self, key: &str) -> Option<&Map> {
        match self.get(key)? {
            Nbt::Compound(m) => Some(m),
            _ => None,
        }
    }

    fn compound_mut(&mut self, key: &str) -> Option<&mut Map> {
        match self.get_mut(key)? {
            Nbt::Compound(m) => Some(m),
            _ => None,
        }
    }

    fn list_mut(&mut self, key: &str) -> Option<&mut Vec<Nbt>> {
        match self.get_mut(key)? {
            Nbt::List(l) => Some(l),
            _ => None,
        }
    }

    fn put(&mut self, key: &str, value: Nbt) {
        self.insert(key.to_string(), value);
    }

    fn rename(&mut self, from: &str, to: &str) {
        if let Some(v) = self.remove(from) {
            self.put(to, v);
        }
    }

    fn drop_all(&mut self, keys: &[&str]) {
        for k in keys {
            self.remove(*k);
        }
    }

    fn each(&mut self, key: &str, mut change: impl FnMut(&mut Map)) {
        for v in self.list_mut(key).into_iter().flatten() {
            if let Nbt::Compound(m) = v {
                change(m);
            }
        }
    }
}

/// `ExtraDataFixUtils.dyeColorIdToName`.
pub(super) fn dye(id: i32) -> &'static str {
    match id {
        1 => "orange",
        2 => "magenta",
        3 => "light_blue",
        4 => "yellow",
        5 => "lime",
        6 => "pink",
        7 => "gray",
        8 => "light_gray",
        9 => "cyan",
        10 => "purple",
        11 => "blue",
        12 => "brown",
        13 => "green",
        14 => "red",
        15 => "black",
        _ => "white",
    }
}

/// `ExtraDataFixUtils.fixInlineBlockPos`.
pub(super) fn inline_pos(m: &mut Map, from: [&str; 3], to: &str) {
    if from.iter().all(|k| m.has_number(k)) {
        let at = from.map(|k| m.int(k, 0));
        m.drop_all(&from);
        m.put(to, ints(&at));
    }
}

/// Renames a position field and gives it the form of `ExtraDataFixUtils.fixBlockPos`.
pub(super) fn block_pos(m: &mut Map, from: &str, to: &str) {
    if let Some(v) = m.remove(from) {
        let at = match &v {
            Nbt::Compound(p) if ["X", "Y", "Z"].iter().all(|k| p.has_number(k)) => {
                ints(&["X", "Y", "Z"].map(|k| p.int(k, 0)))
            }
            _ => v,
        };
        m.put(to, at);
    }
}
