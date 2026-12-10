//! Enchantments as the game's registries hold them: the `enchantment` registry in its own order,
//! its tags, and the `enchantment_provider` registry, as the bench mod dumps them.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

/// `Enchantment.Cost`: `base + per_level_above_first * (level - 1)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub base: i32,
    pub per_level_above_first: i32,
}

impl Cost {
    /// `Cost.calculate`.
    pub fn calculate(self, level: i32) -> i32 {
        self.base + self.per_level_above_first * (level - 1)
    }

    fn from_json(v: Option<&Value>) -> Cost {
        let int = |k: &str| v.and_then(|v| v.get(k)).and_then(Value::as_i64).unwrap_or(0) as i32;
        Cost { base: int("base"), per_level_above_first: int("per_level_above_first") }
    }
}

/// A `HolderSet` as `RegistryCodecs.holderSet` writes it: a `#tag`, or ids (one id alone is
/// written as a plain string).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HolderSet {
    Tag(String),
    Direct(Vec<String>),
}

impl HolderSet {
    pub fn from_json(v: &Value) -> Option<HolderSet> {
        match v {
            Value::String(s) => Some(match s.strip_prefix('#') {
                Some(tag) => HolderSet::Tag(tag.to_string()),
                None => HolderSet::Direct(vec![s.clone()]),
            }),
            Value::Array(a) => Some(HolderSet::Direct(a.iter().filter_map(Value::as_str).map(str::to_string).collect())),
            _ => None,
        }
    }

    /// The ids in the set, in its order, with `tags` giving each tag's contents.
    pub fn ids<'a>(&'a self, tags: &'a BTreeMap<String, Vec<String>>) -> &'a [String] {
        match self {
            HolderSet::Tag(t) => tags.get(t).map_or(&[], Vec::as_slice),
            HolderSet::Direct(ids) => ids,
        }
    }
}

/// One `Enchantment` with its `EnchantmentDefinition`.
#[derive(Clone, Debug)]
pub struct Enchantment {
    pub id: String,
    /// `description`, as a text component.
    pub description: Value,
    /// `supported_items`: the items it may go on (an item set).
    pub supported_items: HolderSet,
    /// `primary_items`: the items an enchanting table offers it for, if narrower.
    pub primary_items: Option<HolderSet>,
    pub weight: i32,
    pub max_level: i32,
    pub min_cost: Cost,
    pub max_cost: Cost,
    pub anvil_cost: i32,
    /// `slots`: the equipment slot groups it works in, such as `mainhand` or `armor`.
    pub slots: Vec<String>,
    /// `exclusive_set`: the enchantments it does not go with.
    pub exclusive_set: Option<HolderSet>,
    /// `effects`, as the codec writes them.
    pub effects: Value,
}

impl Enchantment {
    /// Reads one enchantment as `Enchantment.DIRECT_CODEC` writes it.
    pub fn from_json(id: &str, v: &Value) -> Option<Enchantment> {
        let int = |k: &str| v.get(k).and_then(Value::as_i64).map(|n| n as i32);
        Some(Enchantment {
            id: id.to_string(),
            description: v.get("description").cloned().unwrap_or(Value::Null),
            supported_items: HolderSet::from_json(v.get("supported_items")?)?,
            primary_items: v.get("primary_items").and_then(HolderSet::from_json),
            weight: int("weight")?,
            max_level: int("max_level")?,
            min_cost: Cost::from_json(v.get("min_cost")),
            max_cost: Cost::from_json(v.get("max_cost")),
            anvil_cost: int("anvil_cost").unwrap_or(0),
            slots: v.get("slots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            exclusive_set: v.get("exclusive_set").and_then(HolderSet::from_json),
            effects: v.get("effects").cloned().unwrap_or(Value::Object(Map::new())),
        })
    }

    /// `getMinLevel`.
    pub fn min_level(&self) -> i32 {
        1
    }

    /// `getMinCost`.
    pub fn min_cost(&self, level: i32) -> i32 {
        self.min_cost.calculate(level)
    }

    /// `getMaxCost`.
    pub fn max_cost(&self, level: i32) -> i32 {
        self.max_cost.calculate(level)
    }
}

/// The enchantment registry, its tags and the enchantment providers.
#[derive(Clone, Debug, Default)]
pub struct Enchantments {
    /// Every enchantment, in the registry's order (`listElements`).
    pub list: Vec<Enchantment>,
    /// Every enchantment tag by id (`minecraft:on_random_loot`, no `#`), its ids in its order.
    pub tags: BTreeMap<String, Vec<String>>,
    /// The `enchantment_provider` registry, each provider as its codec writes it, by id.
    pub providers: Map<String, Value>,
    by_id: HashMap<String, usize>,
}

impl Enchantments {
    /// Reads the dumped `enchantments` (`[[id, definition], ...]`), the enchantment tags and
    /// the providers. Entries the simulator cannot read are left out.
    pub fn new(list: &[(String, Value)], tags: BTreeMap<String, Vec<String>>, providers: Map<String, Value>) -> Enchantments {
        let list: Vec<Enchantment> = list.iter().filter_map(|(id, v)| Enchantment::from_json(id, v)).collect();
        let by_id = list.iter().enumerate().map(|(i, e)| (e.id.clone(), i)).collect();
        Enchantments { list, tags, providers, by_id }
    }

    /// Reads them from JSON written as the bench mod writes them: `{"enchantments": [...],
    /// "registry_tags": {"minecraft:enchantment": {...}}, "enchantment_providers": {...}}`; the
    /// keys may be missing.
    pub fn from_json(v: &Value) -> Enchantments {
        let list: Vec<(String, Value)> = v
            .get("enchantments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row.get(0)?.as_str()?.to_string(), row.get(1)?.clone())))
            .collect();
        let tags = v.pointer("/registry_tags/minecraft:enchantment").map(read_tags).unwrap_or_default();
        let providers = v.get("enchantment_providers").and_then(Value::as_object).cloned().unwrap_or_default();
        Enchantments::new(&list, tags, providers)
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Enchantment> {
        self.by_id.get(&full(id)).map(|&i| &self.list[i])
    }

    /// The ids of a tag (`minecraft:tradeable`, with or without `#`), in its order.
    pub fn tag(&self, tag: &str) -> &[String] {
        self.tags.get(&full(tag.trim_start_matches('#'))).map_or(&[], Vec::as_slice)
    }

    /// Whether the enchantment `id` is in `set`.
    pub fn set_contains(&self, set: &HolderSet, id: &str) -> bool {
        let id = full(id);
        set.ids(&self.tags).iter().any(|x| full(x) == id)
    }

    /// `Enchantment.areCompatible`: different, and neither in the other's exclusive set.
    pub fn compatible(&self, a: &str, b: &str) -> bool {
        if full(a) == full(b) {
            return false;
        }
        let excludes = |x: &str, y: &str| self.get(x).and_then(|e| e.exclusive_set.as_ref()).is_some_and(|s| self.set_contains(s, y));
        !excludes(a, b) && !excludes(b, a)
    }
}

/// Reads registry tags written as `{tag: [ids]}`.
pub fn read_tags(v: &Value) -> BTreeMap<String, Vec<String>> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, ids)| (k.clone(), ids.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()))
        .collect()
}

/// An id with its namespace, `minecraft:` when it has none.
fn full(id: &str) -> String {
    if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few enchantments as the game's codec writes them (values from `Enchantments.bootstrap`).
    const FIXTURE: &str = r##"{
        "enchantments": [
            ["minecraft:protection", {"anvil_cost": 1, "description": {"translate": "enchantment.minecraft.protection"},
              "exclusive_set": "#minecraft:exclusive_set/armor", "max_cost": {"base": 12, "per_level_above_first": 11},
              "max_level": 4, "min_cost": {"base": 1, "per_level_above_first": 11}, "slots": ["armor"],
              "supported_items": "#minecraft:enchantable/armor", "weight": 10}],
            ["minecraft:fire_protection", {"anvil_cost": 2, "description": {"translate": "enchantment.minecraft.fire_protection"},
              "exclusive_set": "#minecraft:exclusive_set/armor", "max_cost": {"base": 18, "per_level_above_first": 8},
              "max_level": 4, "min_cost": {"base": 10, "per_level_above_first": 8}, "slots": ["armor"],
              "supported_items": "#minecraft:enchantable/armor", "weight": 5}],
            ["minecraft:sharpness", {"anvil_cost": 1, "description": {"translate": "enchantment.minecraft.sharpness"},
              "exclusive_set": "#minecraft:exclusive_set/damage", "max_cost": {"base": 21, "per_level_above_first": 11},
              "max_level": 5, "min_cost": {"base": 1, "per_level_above_first": 11}, "primary_items": "#minecraft:enchantable/sword",
              "slots": ["mainhand"], "supported_items": "#minecraft:enchantable/sharp_weapon", "weight": 10}],
            ["minecraft:mending", {"anvil_cost": 4, "description": {"translate": "enchantment.minecraft.mending"},
              "max_cost": {"base": 75, "per_level_above_first": 25}, "max_level": 1,
              "min_cost": {"base": 25, "per_level_above_first": 25}, "slots": ["any"],
              "supported_items": "#minecraft:enchantable/durability", "weight": 2}]
        ],
        "registry_tags": {"minecraft:enchantment": {
            "minecraft:exclusive_set/armor": ["minecraft:protection", "minecraft:fire_protection"],
            "minecraft:treasure": ["minecraft:mending"]
        }},
        "enchantment_providers": {"minecraft:mob_spawn_equipment": {"type": "minecraft:by_cost_with_difficulty",
            "enchantments": "#minecraft:on_mob_spawn_equipment", "min_cost": 5, "max_cost_span": 17}}
    }"##;

    #[test]
    fn the_registry_keeps_its_order_costs_sets_and_tags() {
        let e = Enchantments::from_json(&serde_json::from_str(FIXTURE).unwrap());
        let ids: Vec<&str> = e.list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["minecraft:protection", "minecraft:fire_protection", "minecraft:sharpness", "minecraft:mending"]);
        let sharp = e.get("sharpness").unwrap();
        assert_eq!((sharp.weight, sharp.max_level, sharp.min_cost(3), sharp.max_cost(3)), (10, 5, 23, 43));
        assert_eq!(sharp.supported_items, HolderSet::Tag("minecraft:enchantable/sharp_weapon".into()));
        assert_eq!(sharp.primary_items, Some(HolderSet::Tag("minecraft:enchantable/sword".into())));
        assert!(e.get("mending").unwrap().primary_items.is_none());
        assert_eq!(e.tag("#minecraft:treasure"), ["minecraft:mending"]);
        assert!(!e.compatible("protection", "minecraft:fire_protection"));
        assert!(!e.compatible("sharpness", "sharpness"));
        assert!(e.compatible("sharpness", "protection"));
        assert_eq!(e.providers["minecraft:mob_spawn_equipment"]["min_cost"], 5);
    }

    #[test]
    fn data_without_the_registry_reads_as_empty() {
        let e = Enchantments::from_json(&serde_json::json!({}));
        assert!(e.is_empty());
        assert!(e.tag("minecraft:tradeable").is_empty());
    }
}
