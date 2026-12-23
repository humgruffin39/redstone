//! `AttributeMap` and `AttributeInstance`: each attribute's base value and the modifiers on it.
//! The game keeps a value's modifiers in hash maps; here they apply in the order they were added,
//! which only matters to rounding when two of the same operation sit on one attribute.

use super::tables::{ATTRIBUTES, TypeInfo};

/// `AttributeModifier.Operation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    AddValue,
    AddMultipliedBase,
    AddMultipliedTotal,
}

impl Operation {
    pub(crate) fn parse(s: &str) -> Operation {
        match s {
            "add_multiplied_base" => Operation::AddMultipliedBase,
            "add_multiplied_total" => Operation::AddMultipliedTotal,
            _ => Operation::AddValue,
        }
    }
}

/// `AttributeModifier`.
#[derive(Clone, Debug, PartialEq)]
pub struct Modifier {
    pub id: String,
    pub amount: f64,
    pub op: Operation,
}

/// `AttributeInstance`.
#[derive(Clone, Debug)]
pub struct Attribute {
    pub id: &'static str,
    pub base: f64,
    pub modifiers: Vec<Modifier>,
}

/// `AttributeMap`, with the instances the type's `AttributeSupplier` gives.
#[derive(Clone, Debug)]
pub struct AttributeMap {
    pub attrs: Vec<Attribute>,
    /// `getAttributesToUpdate`: those changed since `refreshDirtyAttributes` last looked.
    pub(crate) dirty: Vec<&'static str>,
}

/// `RangedAttribute`'s default, minimum and maximum.
fn range(id: &str) -> (f64, f64, f64) {
    ATTRIBUTES.iter().find(|a| a.id == id).map_or((0.0, f64::MIN, f64::MAX), |a| (a.default, a.min, a.max))
}

impl AttributeMap {
    pub(crate) fn new(info: &TypeInfo) -> AttributeMap {
        let attrs = info
            .attributes
            .iter()
            .filter_map(|(id, base)| {
                let id = ATTRIBUTES.iter().find(|a| a.id == *id)?.id;
                Some(Attribute { id, base: *base, modifiers: Vec::new() })
            })
            .collect();
        AttributeMap { attrs, dirty: Vec::new() }
    }

    fn get(&self, id: &str) -> Option<&Attribute> {
        self.attrs.iter().find(|a| a.id == id)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Attribute> {
        self.attrs.iter_mut().find(|a| a.id == id)
    }

    /// Whether the entity has the attribute (`getInstance` is not null).
    pub fn has(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// `AttributeMap.getValue`: `AttributeInstance.calculateValue`, sanitized into the range.
    pub fn value(&self, id: &str) -> f64 {
        let (default, min, max) = range(id);
        let Some(a) = self.get(id) else { return default };
        let mut base = a.base;
        for m in a.modifiers.iter().filter(|m| m.op == Operation::AddValue) {
            base += m.amount;
        }
        let mut result = base;
        for m in a.modifiers.iter().filter(|m| m.op == Operation::AddMultipliedBase) {
            result += base * m.amount;
        }
        for m in a.modifiers.iter().filter(|m| m.op == Operation::AddMultipliedTotal) {
            result *= 1.0 + m.amount;
        }
        if result.is_nan() { min } else { result.clamp(min, max) }
    }

    /// `getBaseValue`.
    pub fn base(&self, id: &str) -> f64 {
        self.get(id).map_or(range(id).0, |a| a.base)
    }

    /// `setBaseValue`.
    pub fn set_base(&mut self, id: &str, v: f64) {
        if let Some(a) = self.get_mut(id)
            && a.base != v
        {
            a.base = v;
            let id = a.id;
            self.mark(id);
        }
    }

    fn mark(&mut self, id: &'static str) {
        if !self.dirty.contains(&id) {
            self.dirty.push(id);
        }
    }

    /// `AttributeMap.pack`: every attribute with its base and modifiers. The simulator does not
    /// tell the game's transient modifiers (worn equipment's, which are not saved) from the rest.
    pub(crate) fn saved(&self) -> rdk_core::nbt::Nbt {
        use rdk_core::nbt::Nbt;
        let one = |a: &Attribute| {
            let mut m = std::collections::HashMap::from([
                ("id".to_string(), Nbt::String(a.id.to_string())),
                ("base".to_string(), rdk_core::nbt::double(a.base)),
            ]);
            if !a.modifiers.is_empty() {
                let mods = a.modifiers.iter().map(|md| {
                    let op = match md.op {
                        Operation::AddValue => "add_value",
                        Operation::AddMultipliedBase => "add_multiplied_base",
                        Operation::AddMultipliedTotal => "add_multiplied_total",
                    };
                    Nbt::Compound(std::collections::HashMap::from([
                        ("id".to_string(), Nbt::String(md.id.clone())),
                        ("amount".to_string(), rdk_core::nbt::double(md.amount)),
                        ("operation".to_string(), Nbt::String(op.to_string())),
                    ]))
                });
                m.insert("modifiers".into(), Nbt::List(mods.collect()));
            }
            Nbt::Compound(m)
        };
        Nbt::List(self.attrs.iter().map(one).collect())
    }

    /// `getModifier`.
    pub fn modifier(&self, attr: &str, id: &str) -> Option<&Modifier> {
        self.get(attr)?.modifiers.iter().find(|m| m.id == id)
    }

    /// `removeModifier(id)` then `addTransientModifier` or `addPermanentModifier`.
    pub fn add_modifier(&mut self, attr: &str, m: Modifier) {
        self.remove_modifier(attr, &m.id);
        if let Some(a) = self.get_mut(attr) {
            a.modifiers.push(m);
            let id = a.id;
            self.mark(id);
        }
    }

    /// `addOrUpdateTransientModifier`: one already there keeps its place among the others.
    pub fn add_or_update_modifier(&mut self, attr: &str, m: Modifier) {
        let Some(a) = self.get_mut(attr) else { return };
        match a.modifiers.iter_mut().find(|o| o.id == m.id) {
            Some(old) => *old = m,
            None => a.modifiers.push(m),
        }
        let id = a.id;
        self.mark(id);
    }

    /// `removeModifier(id)`.
    pub fn remove_modifier(&mut self, attr: &str, id: &str) -> bool {
        let Some(a) = self.get_mut(attr) else { return false };
        let Some(k) = a.modifiers.iter().position(|m| m.id == id) else { return false };
        a.modifiers.remove(k);
        let id = a.id;
        self.mark(id);
        true
    }
}
