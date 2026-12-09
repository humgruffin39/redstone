//! Crafting recipes as the game's data files write them, and the matching `RecipeMap.getRecipesFor`
//! does for a crafting grid: shaped (also mirrored), shapeless and transmute recipes. Special
//! recipes (dyeing, fireworks, map copies and the like) are kept by name only.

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
    /// A recipe with code of its own, by its type.
    Special(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub id: String,
    pub kind: RecipeKind,
    /// The result item, or none for a transmute that keeps the input item.
    pub result: Option<String>,
    pub count: u32,
    /// Whether the result carries components the simulator cannot write in the game's form.
    pub result_components: bool,
}

/// What a grid crafts into.
#[derive(Clone, Debug, PartialEq)]
pub struct Crafted {
    pub recipe: String,
    pub item: String,
    pub count: u32,
    /// The grid cell whose components the result keeps (transmute recipes).
    pub keep_components_of: Option<usize>,
}

fn ingredient(v: &Value) -> Option<Ingredient> {
    match v {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string)).collect(),
        _ => None,
    }
}

fn result_of(v: Option<&Value>) -> (Option<String>, u32, bool) {
    match v {
        Some(Value::String(s)) => (Some(s.clone()), 1, false),
        Some(Value::Object(m)) => (
            m.get("id").and_then(Value::as_str).map(str::to_string),
            m.get("count").and_then(Value::as_u64).unwrap_or(1) as u32,
            m.get("components").is_some_and(|c| c.as_object().is_some_and(|o| !o.is_empty())),
        ),
        _ => (None, 1, false),
    }
}

impl Recipe {
    /// Reads one recipe as the bench mod dumps it: the data file's JSON plus `id`.
    pub fn from_json(v: &Value) -> Option<Recipe> {
        let id = v.get("id")?.as_str()?.to_string();
        let ty = v.get("type")?.as_str()?.trim_start_matches("minecraft:").to_string();
        let (result, count, result_components) = result_of(v.get("result"));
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
            _ => RecipeKind::Special(ty),
        };
        Some(Recipe { id, kind, result, count, result_components })
    }
}

/// One cell of a crafting grid: the item and its components, as the game writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub item: String,
    pub components: Option<String>,
}

impl GameData {
    fn takes(&self, ing: &Ingredient, item: &str) -> bool {
        ing.iter().any(|w| match w.strip_prefix('#') {
            Some(tag) => self.item(item).is_some_and(|i| i.has_tag(tag)),
            None => w == item,
        })
    }

    /// `CraftingInput.ofPositioned` then the first recipe that `matches`, in the game's order.
    /// `grid` is the crafter's 3 by 3 slots, row by row.
    pub fn craft(&self, grid: &[Option<Cell>; 9]) -> Result<Option<Crafted>, String> {
        let used: Vec<usize> = (0..9).filter(|&i| grid[i].is_some()).collect();
        if used.is_empty() {
            return Ok(None);
        }
        let (left, right) = (used.iter().map(|i| i % 3).min().unwrap(), used.iter().map(|i| i % 3).max().unwrap());
        let (top, bottom) = (used.iter().map(|i| i / 3).min().unwrap(), used.iter().map(|i| i / 3).max().unwrap());
        let (w, h) = (right - left + 1, bottom - top + 1);
        let input: Vec<Option<&Cell>> = (0..w * h).map(|i| grid[(top + i / w) * 3 + left + i % w].as_ref()).collect();
        let at = |i: usize| (top + i / w) * 3 + left + i % w;
        let count = used.len();
        let mut special = Vec::new();
        for r in &self.recipes {
            let hit = match &r.kind {
                RecipeKind::Shaped { width, height, cells } => {
                    *width == w
                        && *height == h
                        && cells.iter().filter(|c| c.is_some()).count() == count
                        && [true, false].iter().any(|&flip| {
                            (0..h).all(|y| {
                                (0..w).all(|x| {
                                    let want = &cells[if flip { w - x - 1 } else { x } + y * w];
                                    match (want, input[x + y * w]) {
                                        (None, None) => true,
                                        (Some(ing), Some(c)) => self.takes(ing, &c.item),
                                        _ => false,
                                    }
                                })
                            })
                        })
                }
                RecipeKind::Shapeless(ings) => {
                    ings.len() == count && {
                        let items: Vec<&str> = input.iter().flatten().map(|c| c.item.as_str()).collect();
                        self.assign(ings, &items, 0, &mut vec![false; items.len()])
                    }
                }
                RecipeKind::Transmute { input: inp, material, min, max, add_count } => {
                    if count < min + 1 || count > max + 1 {
                        false
                    } else {
                        let mut found = None;
                        let mut mats = 0;
                        let mut ok = true;
                        for (i, c) in input.iter().enumerate() {
                            let Some(c) = c else { continue };
                            if self.takes(inp, &c.item) {
                                if found.is_some() {
                                    ok = false;
                                    break;
                                }
                                found = Some((i, *c));
                            } else if self.takes(material, &c.item) {
                                mats += 1;
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        match (ok, found) {
                            (true, Some((_, c))) if (*min..=*max).contains(&mats) => {
                                let size = if *add_count { mats as u32 + r.count } else { r.count };
                                size != 1 || r.result.as_ref().is_some_and(|out| out != &c.item)
                            }
                            _ => false,
                        }
                    }
                }
                RecipeKind::Special(ty) => {
                    special.push(ty.as_str());
                    false
                }
            };
            if hit {
                let mut out =
                    Crafted { recipe: r.id.clone(), item: String::new(), count: r.count, keep_components_of: None };
                if let RecipeKind::Transmute { input: inp, material, add_count, .. } = &r.kind {
                    let (i, c) = input
                        .iter()
                        .enumerate()
                        .find_map(|(i, c)| c.filter(|c| self.takes(inp, &c.item)).map(|c| (i, c)))
                        .unwrap();
                    if *add_count {
                        out.count += input
                            .iter()
                            .flatten()
                            .filter(|c| self.takes(material, &c.item) && !self.takes(inp, &c.item))
                            .count() as u32;
                    }
                    out.item = r.result.clone().unwrap_or_else(|| c.item.clone());
                    out.keep_components_of = Some(at(i));
                } else {
                    out.item = r.result.clone().unwrap_or_default();
                }
                if r.result_components {
                    return Err(format!("{} gives an item with components the simulator does not copy", r.id));
                }
                return Ok(Some(out));
            }
        }
        if special.is_empty() {
            Ok(None)
        } else {
            Err("no plain recipe matches; a special recipe (dyeing, fireworks and the like) might".to_string())
        }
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
