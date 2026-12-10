//! Cooking recipes as the game's data files write them (`AbstractCookingRecipe`): smelting,
//! blasting, smoking and campfire cooking, each one ingredient that turns into a result after
//! its cooking time.

use crate::data::GameData;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Cooking {
    pub id: String,
    /// The recipe type without its namespace: `smelting`, `blasting`, `smoking` or
    /// `campfire_cooking`.
    pub kind: String,
    /// The items it takes, each an item id or `#tag`.
    pub ingredient: Vec<String>,
    /// The item it gives, how many, and its components as the game saves them.
    pub result: (String, u32, Option<String>),
    /// `cookingtime`, in ticks at speed 1.
    pub time: i32,
    /// `experience`, per item cooked.
    pub experience: f32,
}

pub const KINDS: [&str; 4] = ["smelting", "blasting", "smoking", "campfire_cooking"];

impl Cooking {
    /// Reads one recipe as the bench mod dumps it; `None` for other recipe types.
    pub fn from_json(v: &Value) -> Option<Cooking> {
        let kind = v.get("type")?.as_str()?.trim_start_matches("minecraft:");
        if !KINDS.contains(&kind) {
            return None;
        }
        let ingredient = match v.get("ingredient")? {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<_>>()?,
            _ => return None,
        };
        let r = v.get("result")?;
        let item = r.get("id")?.as_str()?.to_string();
        let count = r.get("count").and_then(Value::as_u64).unwrap_or(1) as u32;
        let components = r
            .get("components")
            .filter(|c| c.as_object().is_some_and(|o| !o.is_empty()))
            .map(|c| crate::nbt::to_snbt(&crate::brewing::json_to_nbt(c)));
        Some(Cooking {
            id: v.get("id")?.as_str()?.to_string(),
            kind: kind.to_string(),
            ingredient,
            result: (item, count, components),
            time: v.get("cookingtime")?.as_i64()? as i32,
            experience: v.get("experience").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        })
    }
}

impl GameData {
    /// `RecipeManager.getRecipeFor` of a cooking kind: the first recipe by id whose ingredient
    /// takes the item. Ingredients look at the item alone, not its components.
    pub fn cook(&self, kind: &str, item: &str) -> Option<&Cooking> {
        self.cooking.iter().find(|c| {
            c.kind == kind
                && c.ingredient.iter().any(|w| match w.strip_prefix('#') {
                    Some(tag) => self.item(item).is_some_and(|i| i.has_tag(tag)),
                    None => w == item,
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smelting_recipe_reads_its_ingredient_result_and_time() {
        let v: Value = serde_json::from_str(
            r##"{"id":"minecraft:iron_ingot_from_smelting_raw_iron","type":"minecraft:smelting","category":"misc","ingredient":"minecraft:raw_iron","result":{"id":"minecraft:iron_ingot"},"experience":0.7,"cookingtime":200}"##,
        )
        .unwrap();
        let c = Cooking::from_json(&v).unwrap();
        assert_eq!(c.kind, "smelting");
        assert_eq!(c.ingredient, vec!["minecraft:raw_iron".to_string()]);
        assert_eq!(c.result, ("minecraft:iron_ingot".to_string(), 1, None));
        assert_eq!(c.time, 200);
    }
}
