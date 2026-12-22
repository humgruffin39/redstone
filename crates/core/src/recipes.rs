//! Crafting recipes as the game's data files write them, and the matching of those that look at
//! items alone: shaped (also mirrored) and shapeless ones. The others look at the components of
//! the items too, which the simulator does (`rdk_sim::crafting`); recipes with code of their own
//! (dyeing, fireworks, copies of books and the like) are kept with their fields.

use crate::data::GameData;
use serde_json::Value;

/// One ingredient: the items it takes, each an item id or `#tag`.
pub type Ingredient = Vec<String>;

#[derive(Clone, Debug, PartialEq)]
pub enum RecipeKind {
    Shaped {
        width: usize,
        height: usize,
        cells: Vec<Option<Ingredient>>,
    },
    Shapeless(Vec<Ingredient>),
    /// `TransmuteRecipe`: one `input` item plus `min..=max` of `material`; the result keeps the
    /// input's components and, with no result item, the input item itself.
    Transmute {
        input: Ingredient,
        material: Ingredient,
        min: usize,
        max: usize,
        add_count: bool,
    },
    /// A recipe with code of its own, by its type, with its data file's fields.
    Special(String, Value),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub id: String,
    pub kind: RecipeKind,
    /// The result item, or none for a transmute that keeps the input item.
    pub result: Option<String>,
    pub count: u32,
    /// The components the result has beside its item's own, as the data file writes them.
    pub components: Option<Value>,
}

/// `CraftingInput`: a crafting grid cut to the rows and columns that hold something.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub width: usize,
    /// The items, row by row.
    pub items: &'a [Option<&'a str>],
}

/// Reads an ingredient of a recipe's data.
pub fn ingredient(v: &Value) -> Option<Ingredient> {
    match v {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string)).collect(),
        _ => None,
    }
}

fn result_of(v: Option<&Value>) -> (Option<String>, u32, Option<Value>) {
    match v {
        Some(Value::String(s)) => (Some(s.clone()), 1, None),
        Some(Value::Object(m)) => (
            m.get("id").and_then(Value::as_str).map(str::to_string),
            m.get("count").and_then(Value::as_u64).unwrap_or(1) as u32,
            m.get("components").filter(|c| c.as_object().is_some_and(|o| !o.is_empty())).cloned(),
        ),
        _ => (None, 1, None),
    }
}

/// The id of a recipe a player can learn, one that is not `Recipe.isSpecial`, and how many
/// `Recipe.display` gives: one, or one for each number of materials a transmute takes.
pub fn learnable(v: &Value) -> Option<(String, u32)> {
    let ty = v.get("type")?.as_str()?.trim_start_matches("minecraft:");
    if ty.starts_with("crafting_special_") || matches!(ty, "crafting_decorated_pot" | "brewing") {
        return None;
    }
    let displays = match ty {
        "crafting_transmute" => match Recipe::from_json(v)?.kind {
            RecipeKind::Transmute { min, max, .. } => (max + 1).saturating_sub(min) as u32,
            _ => 1,
        },
        _ => 1,
    };
    Some((v.get("id")?.as_str()?.to_string(), displays))
}

impl Recipe {
    /// Reads one recipe as the bench mod dumps it: the data file's JSON plus `id`.
    pub fn from_json(v: &Value) -> Option<Recipe> {
        let id = v.get("id")?.as_str()?.to_string();
        let ty = v.get("type")?.as_str()?.trim_start_matches("minecraft:").to_string();
        let (result, count, components) = result_of(v.get("result"));
        let kind = match ty.as_str() {
            "crafting_shaped" => {
                let rows: Vec<&str> = v.get("pattern")?.as_array()?.iter().filter_map(Value::as_str).collect();
                let key = v.get("key")?.as_object()?;
                let width = rows.iter().map(|r| r.chars().count()).max()?;
                let mut cells = Vec::new();
                for r in &rows {
                    for c in r.chars().chain(std::iter::repeat(' ')).take(width) {
                        cells.push(if c == ' ' { None } else { Some(ingredient(key.get(&c.to_string())?)?) });
                    }
                }
                RecipeKind::Shaped { width, height: rows.len(), cells }
            }
            "crafting_shapeless" => {
                RecipeKind::Shapeless(v.get("ingredients")?.as_array()?.iter().map(ingredient).collect::<Option<_>>()?)
            }
            "crafting_transmute" => {
                let (min, max) = match v.get("material_count") {
                    None => (1, 1),
                    Some(Value::Number(n)) => (n.as_u64()? as usize, n.as_u64()? as usize),
                    Some(Value::Object(m)) => (
                        m.get("min").and_then(Value::as_u64).unwrap_or(1) as usize,
                        m.get("max").and_then(Value::as_u64).unwrap_or(8) as usize,
                    ),
                    _ => return None,
                };
                RecipeKind::Transmute {
                    input: ingredient(v.get("input")?)?,
                    material: ingredient(v.get("material")?)?,
                    min,
                    max,
                    add_count: v.get("add_material_count_to_result").and_then(Value::as_bool).unwrap_or(false),
                }
            }
            _ => RecipeKind::Special(ty, v.clone()),
        };
        Some(Recipe { id, kind, result, count, components })
    }
}

impl GameData {
    /// `Ingredient.acceptsItem`.
    pub fn takes(&self, ing: &Ingredient, item: &str) -> bool {
        ing.iter().any(|w| match w.strip_prefix('#') {
            Some(tag) => self.item(item).is_some_and(|i| i.has_tag(tag)),
            None => w == item,
        })
    }

    /// `ShapedRecipePattern.matches`: as it is or mirrored.
    pub fn fits_shape(&self, size: (usize, usize), cells: &[Option<Ingredient>], input: Input) -> bool {
        let Input { width: w, items } = input;
        size == (w, items.len() / w)
            && [true, false].iter().any(|&flip| {
                items.iter().enumerate().all(|(i, item)| {
                    let (x, y) = (i % w, i / w);
                    match (&cells[if flip { w - x - 1 } else { x } + y * w], item) {
                        (None, None) => true,
                        (Some(ing), Some(item)) => self.takes(ing, item),
                        _ => false,
                    }
                })
            })
    }

    /// `ShapelessRecipe.matches`: every item goes with an ingredient of its own.
    pub fn fits_shapeless(&self, ings: &[Ingredient], input: Input) -> bool {
        let items: Vec<&str> = input.items.iter().flatten().copied().collect();
        ings.len() == items.len() && self.assign(ings, &items, 0, &mut vec![false; items.len()])
    }

    /// Whether every ingredient gets its own item: `StackedContents.canCraft`.
    fn assign(&self, ings: &[Ingredient], items: &[&str], k: usize, taken: &mut Vec<bool>) -> bool {
        if k == ings.len() {
            return true;
        }
        for i in 0..items.len() {
            if !taken[i] && self.takes(&ings[k], items[i]) {
                taken[i] = true;
                if self.assign(ings, items, k + 1, taken) {
                    return true;
                }
                taken[i] = false;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_file_recipes_read_into_their_kinds() {
        let shaped: Value = serde_json::from_str(
            r##"{"id":"minecraft:hopper","type":"minecraft:crafting_shaped","pattern":["I I","ICI"," I "],"key":{"I":"minecraft:iron_ingot","C":"#minecraft:chests"},"result":{"id":"minecraft:hopper","count":1}}"##,
        )
        .unwrap();
        let r = Recipe::from_json(&shaped).unwrap();
        let RecipeKind::Shaped { width, height, cells } = &r.kind else { panic!() };
        assert_eq!((*width, *height), (3, 3));
        assert_eq!(cells[1], None);
        assert_eq!(cells[4], Some(vec!["#minecraft:chests".to_string()]));
        assert_eq!(r.result.as_deref(), Some("minecraft:hopper"));
    }
}
