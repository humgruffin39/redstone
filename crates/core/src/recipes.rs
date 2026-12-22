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
            _ => RecipeKind::Special(ty, v.clone()),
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
    /// `Ingredient.acceptsItem`.
    pub fn takes(&self, ing: &Ingredient, item: &str) -> bool {
        ing.iter().any(|w| match w.strip_prefix('#') {
            Some(tag) => self.item(item).is_some_and(|i| i.has_tag(tag)),
            None => w == item,
        })
    }

    /// `CraftingInput.ofPositioned` then the first recipe that `matches`, in the game's order.
    /// `grid` is the crafter's 3 by 3 slots, row by row.
    pub fn craft(&self, grid: &[Option<Cell>; 9]) -> Result<Option<Crafted>, String> {
        self.craft_of(&self.recipes, grid)
    }

    /// `Recipe.matches` of one recipe; one with code of its own as far as the items tell.
    pub fn crafts(&self, recipe: &Recipe, grid: &[Option<Cell>; 9]) -> bool {
        !matches!(self.craft_of(std::slice::from_ref(recipe), grid), Ok(None))
    }

    fn craft_of(&self, recipes: &[Recipe], grid: &[Option<Cell>; 9]) -> Result<Option<Crafted>, String> {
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
        for r in recipes {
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
                RecipeKind::Special(ty, v) => {
                    let cells: Vec<Option<&str>> = input.iter().map(|c| c.map(|c| c.item.as_str())).collect();
                    if self.special_may_match(ty, v, &cells, w, h) {
                        special.push(r.id.as_str());
                    }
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
            Err(format!("{} may craft this; what it gives is not simulated", special.join(" or ")))
        }
    }

    /// Whether a recipe with code of its own may match the grid, by its `matches` as far as items
    /// tell: what also hangs on components (banner patterns, book contents, map scale, damage)
    /// counts as a match. `cells` is the grid trimmed to its items, `w` by `h`.
    fn special_may_match(&self, ty: &str, v: &Value, cells: &[Option<&str>], w: usize, h: usize) -> bool {
        let ing = |k: &str| v.get(k).and_then(ingredient);
        let is = |k: &str, item: &str| ing(k).is_some_and(|i| self.takes(&i, item));
        let items: Vec<&str> = cells.iter().flatten().copied().collect();
        let n = items.len();
        let at = |x: usize, y: usize| cells.get(x + y * w).copied().flatten();
        match ty {
            "crafting_dye" | "crafting_special_firework_star_fade" => {
                // The target once, and dyes otherwise; the fade checks for a dye first.
                let dye_first = ty != "crafting_dye";
                let mut target = false;
                let mut dye = false;
                for &it in &items {
                    if dye_first && is("dye", it) {
                        dye = true;
                    } else if is("target", it) {
                        if target {
                            return false;
                        }
                        target = true;
                    } else if is("dye", it) {
                        dye = true;
                    } else {
                        return false;
                    }
                }
                n >= 2 && target && dye
            }
            "crafting_imbue" => {
                w == 3
                    && h == 3
                    && n == 9
                    && (0..3).all(|y| {
                        (0..3).all(|x| {
                            at(x, y).is_some_and(|it| is(if (x, y) == (1, 1) { "source" } else { "material" }, it))
                        })
                    })
            }
            "crafting_decorated_pot" => {
                w == 3
                    && h == 3
                    && n == 4
                    && [("back", 1, 0), ("left", 0, 1), ("right", 2, 1), ("front", 1, 2)]
                        .iter()
                        .all(|&(k, x, y)| at(x, y).is_some_and(|it| is(k, it)))
            }
            "crafting_special_bannerduplicate" => n == 2 && items.iter().all(|it| is("banner", it)),
            "crafting_special_bookcloning" => {
                let sources = items.iter().filter(|it| is("source", it)).count();
                n >= 2 && sources == 1 && items.iter().all(|it| is("source", it) || is("material", it))
            }
            "crafting_special_firework_rocket" => {
                let (mut shell, mut fuel) = (0, 0);
                for &it in &items {
                    if is("shell", it) {
                        shell += 1;
                    } else if is("fuel", it) {
                        fuel += 1;
                    } else if !is("star", it) {
                        return false;
                    }
                }
                n >= 2 && shell == 1 && (1..=3).contains(&fuel)
            }
            "crafting_special_firework_star" => {
                let shapes: Vec<Ingredient> =
                    v.get("shapes").and_then(Value::as_object).map_or(Vec::new(), |m| {
                        m.values().filter_map(ingredient).collect()
                    });
                let (mut twinkle, mut trail, mut fuel, mut dye, mut shape) = (0, 0, 0, false, 0);
                for &it in &items {
                    if is("twinkle", it) {
                        twinkle += 1;
                    } else if is("trail", it) {
                        trail += 1;
                    } else if is("fuel", it) {
                        fuel += 1;
                    } else if is("dye", it) {
                        dye = true;
                    } else if shapes.iter().any(|s| self.takes(s, it)) {
                        shape += 1;
                    } else {
                        return false;
                    }
                }
                n >= 2 && twinkle <= 1 && trail <= 1 && fuel == 1 && shape <= 1 && dye
            }
            "crafting_special_mapextending" => {
                w == 3
                    && h == 3
                    && n == 9
                    && (0..3).all(|y| {
                        (0..3).all(|x| at(x, y).is_some_and(|it| is(if (x, y) == (1, 1) { "map" } else { "material" }, it)))
                    })
            }
            // Two of one item that takes damage; such items stack to one, though not all that do
            // take damage.
            "crafting_special_repairitem" => {
                n == 2 && items[0] == items[1] && self.item(items[0]).is_some_and(|i| i.max_stack == 1)
            }
            "crafting_special_shielddecoration" => {
                let banners = items.iter().filter(|it| is("banner", it)).count();
                n == 2 && banners == 1 && items.iter().any(|it| !is("banner", it) && is("target", it))
            }
            // These are made at blocks of their own.
            "smithing_transform" | "smithing_trim" | "stonecutting" => false,
            // A kind the simulator has not read may match anything.
            _ => true,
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
