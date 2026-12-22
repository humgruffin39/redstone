//! Brewing recipes as the game's data files write them (`BrewingRecipe`), and the checks a
//! brewing stand makes with them: which items go in its bottle slots and its ingredient slot, and
//! what a bottle turns into.

use crate::data::GameData;
use crate::nbt::{Nbt, from_snbt, to_snbt};
use serde_json::Value;

/// `PotionIngredient`: the items it takes, each an item id or `#tag`, and when given, the
/// potions they must hold.
#[derive(Clone, Debug, PartialEq)]
pub struct PotionIngredient {
    pub items: Vec<String>,
    pub potions: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Brewing {
    pub id: String,
    pub input: PotionIngredient,
    pub reagent: PotionIngredient,
    /// The bottle it gives: the item and its components as the game saves them.
    pub output: (String, Option<String>),
}

fn strings(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string)).collect(),
        _ => None,
    }
}

fn potion_ingredient(v: &Value) -> Option<PotionIngredient> {
    let items = strings(v.get("item")?)?;
    let potions = match v.get("potion_contents") {
        None => None,
        Some(p) => {
            // A predicate on effects is code the simulator does not have.
            if p.get("effects").is_some() {
                return None;
            }
            p.get("potions").map(strings).map(Option::unwrap_or_default)
        }
    };
    Some(PotionIngredient { items, potions })
}

/// The only key of an object that stands for a tag JSON has no type for, written as SNBT.
pub const TYPED: &str = "\0snbt";

/// JSON as the game's codecs write it, read back as NBT: whole numbers as ints.
pub fn json_to_nbt(v: &Value) -> Nbt {
    match v {
        Value::Object(m) if m.len() == 1 && m.contains_key(TYPED) => {
            m[TYPED].as_str().and_then(|t| from_snbt(t).ok()).unwrap_or(Nbt::Byte(0))
        }
        Value::Null => Nbt::Compound(Default::default()),
        Value::Bool(b) => Nbt::Byte(*b as i8),
        Value::Number(n) => match n.as_i64() {
            Some(i) if i32::try_from(i).is_ok() => Nbt::Int(i as i32),
            Some(i) => Nbt::Long(i),
            None => Nbt::Double(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => Nbt::String(s.clone()),
        Value::Array(a) => Nbt::List(a.iter().map(json_to_nbt).collect()),
        Value::Object(m) => Nbt::Compound(m.iter().map(|(k, v)| (k.clone(), json_to_nbt(v))).collect()),
    }
}

impl Brewing {
    /// Reads one recipe as the bench mod dumps it; `None` for other recipe types.
    pub fn from_json(v: &Value) -> Option<Brewing> {
        if v.get("type")?.as_str()?.trim_start_matches("minecraft:") != "brewing" {
            return None;
        }
        let out = v.get("output")?;
        let item = out.get("id")?.as_str()?.to_string();
        let components = out
            .get("components")
            .filter(|c| c.as_object().is_some_and(|o| !o.is_empty()))
            .map(|c| to_snbt(&json_to_nbt(c)));
        Some(Brewing {
            id: v.get("id")?.as_str()?.to_string(),
            input: potion_ingredient(v.get("input")?)?,
            reagent: potion_ingredient(v.get("reagent")?)?,
            output: (item, components),
        })
    }
}

/// The potion an item's saved components hold (`potion_contents`' `potion`), if any.
pub fn potion_of(components: Option<&str>) -> Option<String> {
    let c = components?;
    let at = c.find("\"minecraft:potion_contents\":")?;
    let rest = &c[at + "\"minecraft:potion_contents\":".len()..];
    // The short form is the potion's id alone; the full one a compound with `potion`.
    let rest = if rest.starts_with('{') { &rest[rest.find("potion:")? + "potion:".len()..] } else { rest };
    let q = rest.chars().next().filter(|&q| q == '"' || q == '\'')?;
    let body = &rest[1..];
    Some(body[..body.find(q)?].to_string())
}

impl GameData {
    fn takes_item(&self, items: &[String], item: &str) -> bool {
        items.iter().any(|w| match w.strip_prefix('#') {
            Some(tag) => self.item(item).is_some_and(|i| i.has_tag(tag)),
            None => w == item,
        })
    }

    /// `PotionIngredient.test`.
    fn potion_takes(&self, ing: &PotionIngredient, item: &str, components: Option<&str>) -> bool {
        if !self.takes_item(&ing.items, item) {
            return false;
        }
        match &ing.potions {
            None => true,
            Some(want) => potion_of(components).is_some_and(|p| {
                want.iter().any(|w| !w.starts_with('#') && *w == p)
            }),
        }
    }

    /// Whether the item goes in a brewing stand's ingredient slot (`BREWING_REAGENTS`).
    pub fn brewing_reagent(&self, item: &str) -> bool {
        self.brewing.iter().any(|r| self.takes_item(&r.reagent.items, item))
    }

    /// `PotionIngredient.isPotionInput`: whether the item goes in a bottle slot.
    pub fn brewing_input(&self, item: &str) -> bool {
        self.brewing.iter().any(|r| self.takes_item(&r.input.items, item))
            || self.item(item).is_some_and(|i| i.has_tag("minecraft:brewing_potion_inputs"))
    }

    /// The first recipe that turns this bottle with this ingredient, in the game's order.
    pub fn brew(
        &self,
        input: (&str, Option<&str>),
        reagent: (&str, Option<&str>),
    ) -> Option<&Brewing> {
        self.brewing.iter().find(|r| {
            self.potion_takes(&r.input, input.0, input.1) && self.potion_takes(&r.reagent, reagent.0, reagent.1)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_brewing_recipe_and_the_potion_a_bottle_holds() {
        let v: Value = serde_json::from_str(
            r#"{"id":"minecraft:brewing/x","type":"minecraft:brewing",
                "input":{"item":"minecraft:potion","potion_contents":{"potions":"minecraft:water"}},
                "reagent":{"item":"minecraft:nether_wart"},
                "output":{"id":"minecraft:potion","components":{"minecraft:potion_contents":{"potion":"minecraft:awkward"}}}}"#,
        )
        .unwrap();
        let b = Brewing::from_json(&v).unwrap();
        assert_eq!(b.input.potions, Some(vec!["minecraft:water".to_string()]));
        let out = b.output.1.as_deref();
        assert_eq!(out, Some(r#"{"minecraft:potion_contents":{potion:"minecraft:awkward"}}"#));
        assert_eq!(potion_of(out).as_deref(), Some("minecraft:awkward"));
        assert_eq!(potion_of(Some(r#"{"minecraft:potion_contents":"minecraft:water"}"#)).as_deref(), Some("minecraft:water"));
        assert_eq!(potion_of(None), None);
    }
}
