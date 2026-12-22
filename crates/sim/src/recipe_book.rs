//! A click on a recipe in the recipe book of the inventory, a crafting table or a furnace:
//! `ServerPlaceRecipe`, with the search of `StackedContents` for items to make it from. The
//! advancements that unlock recipes are not simulated, so a player finds every recipe in the book,
//! but with `limited_crafting` only those it has been given or has crafted.

use crate::Sim;
use crate::loot::{component, nbt_int};
use crate::menu::Kind;
use crate::world::Stack;
use rdk_core::data::GameData;
use rdk_core::nbt::Nbt;
use rdk_core::recipes::{Ingredient, Recipe, RecipeKind};

/// `Recipe.placementInfo`: the ingredients, which of them each cell takes, and the size of a
/// shaped recipe.
struct Placement {
    ingredients: Vec<Ingredient>,
    cells: Vec<Option<usize>>,
    shape: Option<(usize, usize)>,
}

impl Placement {
    fn of(ingredients: Vec<Ingredient>) -> Placement {
        Placement { cells: (0..ingredients.len()).map(Some).collect(), ingredients, shape: None }
    }

    /// None for a recipe that is `NOT_PLACEABLE`.
    fn of_recipe(recipe: &Recipe) -> Option<Placement> {
        let field = |v: &serde_json::Value, key: &str| -> Option<Ingredient> {
            let v = v.get(key)?;
            match v.as_array() {
                Some(l) => l.iter().map(|x| x.as_str().map(str::to_string)).collect(),
                None => Some(vec![v.as_str()?.to_string()]),
            }
        };
        Some(match &recipe.kind {
            RecipeKind::Shaped { width, height, cells } => {
                let mut n = 0;
                let slots = cells.iter().map(|c| {
                    c.as_ref().map(|_| {
                        n += 1;
                        n - 1
                    })
                });
                let slots = slots.collect();
                let ingredients = cells.iter().flatten().cloned().collect();
                Placement { ingredients, cells: slots, shape: Some((*width, *height)) }
            }
            RecipeKind::Shapeless(l) => Placement::of(l.clone()),
            RecipeKind::Transmute { input, material, max, .. } => {
                let mut l = vec![input.clone()];
                l.extend(std::iter::repeat_n(material.clone(), *max));
                Placement::of(l)
            }
            RecipeKind::Special(ty, v) if ty == "crafting_dye" => {
                Placement::of(vec![field(v, "target")?, field(v, "dye")?])
            }
            RecipeKind::Special(ty, v) if ty == "crafting_imbue" => {
                let mut l = vec![field(v, "material")?; 9];
                l[4] = field(v, "source")?;
                Placement::of(l)
            }
            RecipeKind::Special(..) => return None,
        })
    }
}

/// `StackedContents`: how many of each item there are. The game goes through them in the order of
/// a hash map that differs from one run to the next; here they stay in the order counted.
#[derive(Default)]
struct Contents(Vec<(String, i64)>);

impl Contents {
    /// `StackedItemContents.accountStack`.
    fn count(&mut self, st: &Stack) {
        let n = i64::from(st.count.min(st.max));
        match self.0.iter_mut().find(|(item, _)| *item == st.item) {
            Some(there) => there.1 += n,
            None => self.0.push((st.item.clone(), n)),
        }
    }

    /// `RecipePicker.tryPick`: an item for each ingredient, `amount` of each time, or none if
    /// there are too few.
    fn pick(&self, data: &GameData, ingredients: &[Ingredient], amount: i64) -> Option<Vec<String>> {
        if amount <= 0 {
            return Some(Vec::new());
        }
        let wanted = |item: &str| ingredients.iter().any(|g| data.takes(g, item));
        let mut items: Vec<(&str, i64)> =
            self.0.iter().filter(|(item, n)| *n > 0 && wanted(item)).map(|(item, n)| (item.as_str(), *n)).collect();
        let mut assigned: Vec<Option<usize>> = vec![None; ingredients.len()];
        while let Some(path) = path(data, &items, ingredients, &assigned, amount) {
            items[path[0].0].1 -= amount;
            // Each ingredient on the way passes to the item before it.
            for (item, ingredient) in path {
                assigned[ingredient] = Some(item);
            }
        }
        assigned.into_iter().map(|a| a.map(|item| items[item].0.to_string())).collect()
    }

    /// `RecipePicker.tryPickAll`: the most times the ingredients are there.
    fn most(&self, data: &GameData, ingredients: &[Ingredient]) -> i64 {
        // `getResultUpperBound`.
        let there = |g: &Ingredient| {
            self.0.iter().filter(|(item, _)| data.takes(g, item)).map(|&(_, n)| n).max().unwrap_or(0).max(0)
        };
        let (mut min, mut max) = (0, ingredients.iter().map(there).min().unwrap_or(0) + 1);
        loop {
            let mid = (min + max) / 2;
            if self.pick(data, ingredients, mid).is_none() {
                max = mid;
            } else if max - min <= 1 {
                return mid;
            } else {
                min = mid;
            }
        }
    }
}

/// `tryAssigningNewItem`: the first item with `amount` left that reaches an ingredient without
/// one, by way of ingredients that can take another item: each item with the ingredient it gets.
fn path(
    data: &GameData,
    items: &[(&str, i64)],
    ingredients: &[Ingredient],
    assigned: &[Option<usize>],
    amount: i64,
) -> Option<Vec<(usize, usize)>> {
    // What `clearAllVisited` clears is cleared once for all the items.
    let mut seen_item = vec![false; items.len()];
    let mut seen_ingredient = vec![false; ingredients.len()];
    for start in 0..items.len() {
        if items[start].1 < amount {
            continue;
        }
        seen_item[start] = true;
        let mut way: Vec<(usize, Option<usize>)> = vec![(start, None)];
        while let Some(&(item, through)) = way.last() {
            let last = way.len() - 1;
            if let Some(g) = through {
                let Some(had) = assigned[g] else {
                    return way.into_iter().map(|(item, g)| Some((item, g?))).collect();
                };
                if seen_item[had] {
                    way[last].1 = None;
                } else {
                    seen_item[had] = true;
                    way.push((had, None));
                }
                continue;
            }
            let next = (0..ingredients.len()).find(|&g| {
                !seen_ingredient[g] && assigned[g] != Some(item) && data.takes(&ingredients[g], items[item].0)
            });
            match next {
                Some(g) => {
                    seen_ingredient[g] = true;
                    way[last].1 = Some(g);
                }
                None => {
                    way.pop();
                    // The ingredient that led here has no other item to pass on.
                    if let Some(before) = way.last_mut() {
                        before.1 = None;
                    }
                }
            }
        }
    }
    None
}

/// `PlaceRecipeHelper.placeRecipe`: the grid cell of each cell of a recipe `size` wide and high,
/// in the middle of a grid it is less than half as wide or high as.
fn place_cells(grid: (usize, usize), size: (usize, usize), count: usize) -> Vec<(usize, usize)> {
    let middle = |grid: usize, size: usize| (size * 2 < grid).then(|| (grid - size) / 2);
    let mut out = Vec::new();
    let (mut index, mut y) = (0, 0);
    while y < grid.1 {
        if middle(grid.1, size.1).is_some_and(|start| start > y) {
            index += grid.0;
            y += 1;
        }
        for x in 0..grid.0 {
            if out.len() == count {
                return out;
            }
            let start = middle(grid.0, size.0).unwrap_or(0);
            if (start..start + size.0).contains(&x) {
                out.push((out.len(), index));
            } else if start + size.0 == x {
                index += grid.0 - x;
                break;
            }
            index += 1;
        }
        y += 1;
    }
    out
}

/// `Inventory.isUsableForCrafting`: not damaged, enchanted or named.
fn usable(st: &Stack) -> bool {
    let damaged = component(st, "minecraft:damage").as_ref().and_then(nbt_int).is_some_and(|d| d > 0);
    !damaged && !enchanted(st) && component(st, "minecraft:custom_name").is_none()
}

/// `ItemStack.isEnchanted`.
pub(crate) fn enchanted(st: &Stack) -> bool {
    match component(st, "minecraft:enchantments") {
        Some(Nbt::Compound(m)) => match m.get("levels") {
            Some(Nbt::Compound(levels)) => !levels.is_empty(),
            _ => !m.is_empty(),
        },
        _ => false,
    }
}

impl Sim {
    /// `ServerRecipeBook.addRecipes` or `removeRecipes`: how many displays the book gains or loses.
    pub(crate) fn change_recipes(&mut self, uid: u64, recipes: &[String], gives: bool) -> u32 {
        let data = self.p.clone();
        let Some(p) = self.player_by_id_mut(uid) else { return 0 };
        let of = |id: &String| data.data.learnable.get(id).copied();
        recipes
            .iter()
            .filter_map(|id| {
                let changed = of(id).filter(|_| if gives { p.recipes.insert(id.clone()) } else { p.recipes.remove(id) });
                changed
            })
            .sum()
    }

    /// Whether `limited_crafting` keeps player `i` from the recipe (`RecipeCraftingHolder.setRecipeUsed`).
    pub(crate) fn recipe_withheld(&mut self, i: usize, recipe: &str) -> bool {
        if self.game_rule("limited_crafting") != Some("true") || !self.p.data.learnable.contains_key(recipe) {
            return false;
        }
        let withheld = self.player_state(i).is_none_or(|p| !p.recipes.contains(recipe));
        if withheld {
            let at = self.entities[i].block_pos();
            self.note(at, "limited_crafting withholds a recipe the player was never given; the advancements that unlock recipes are not simulated");
        }
        withheld
    }

    /// Player `player` clicks the recipe `recipe` in the recipe book: its ingredients go from the
    /// inventory into the menu, for one more of it or, with `most`, as many as there are. False if
    /// nothing was put in; when items are missing the menu's slots are emptied too. Mirrors
    /// `ServerGamePacketListenerImpl.handlePlaceRecipe`.
    pub fn player_place_recipe(&mut self, player: u64, recipe: &str, most: bool) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        if self.is_spectator(i) || !self.menu_still_valid(i) {
            return false;
        }
        if self.recipe_withheld(i, recipe) {
            return false;
        }
        let data = self.p.data.clone();
        let furnace = match self.menu(i).map(|m| m.kind) {
            Some(Kind::Furnace) => true,
            Some(Kind::Crafting | Kind::Inventory) => false,
            _ => return false,
        };
        let crafting = data.recipes.iter().find(|r| r.id == recipe).filter(|_| !furnace);
        let (placement, grid) = if furnace {
            let Some(r) = data.cooking.iter().find(|r| r.id == recipe) else { return false };
            (Some(Placement::of(vec![r.ingredient.clone()])), (1, 1))
        } else {
            let w = if self.menu(i).is_some_and(|m| m.kind == Kind::Crafting) { 3 } else { 2 };
            (crafting.and_then(Placement::of_recipe), (w, w))
        };
        let Some(placement) = placement else { return false };
        let inputs: Vec<usize> = if furnace { vec![0] } else { (1..=grid.0 * grid.1).collect() };
        if !self.is_creative(i) && !self.recipe_can_clear(i, &inputs) {
            return false;
        }
        let mut there = Contents::default();
        (0..36).filter_map(|s| self.inv_get(i, s)).filter(usable).for_each(|st| there.count(&st));
        // A furnace counts its fuel and result too, and items that are not `usable`.
        let menu = if furnace { 0..3 } else { 1..inputs.len() + 1 };
        menu.filter_map(|n| self.menu_item(i, n)).filter(|st| furnace || usable(st)).for_each(|st| there.count(&st));
        let matches = match crafting {
            Some(r) => self.menu_grid(i).is_some_and(|g| self.recipe_matches(r, &g).unwrap_or(true)),
            None => self.menu_item(i, 0).is_some_and(|st| data.takes(&placement.ingredients[0], &st.item)),
        };
        let placed = if there.pick(&data, &placement.ingredients, 1).is_none() {
            self.recipe_clear_grid(i, furnace, &inputs);
            false
        } else {
            self.recipe_place(i, &placement, grid, &inputs, &there, matches, most)
        };
        if !furnace {
            // `finishPlacingRecipe`.
            self.show_crafted(i, crafting.map(|r| r.id.as_str()));
        }
        placed
    }

    /// `ServerPlaceRecipe.placeRecipe`.
    #[allow(clippy::too_many_arguments)]
    fn recipe_place(
        &mut self,
        i: usize,
        placement: &Placement,
        grid: (usize, usize),
        inputs: &[usize],
        there: &Contents,
        matches: bool,
        all: bool,
    ) -> bool {
        let data = self.p.data.clone();
        let most = there.most(&data, &placement.ingredients);
        let placed: Vec<Stack> = inputs.iter().filter_map(|&n| self.menu_item(i, n)).collect();
        if matches && placed.iter().any(|st| most.min(i64::from(st.max)) < i64::from(st.count) + 1) {
            return false;
        }
        // `calculateAmountToCraft`.
        let amount = match placed.iter().map(|st| i64::from(st.count)).min() {
            _ if all => most,
            Some(least) if matches => least + 1,
            _ => 1,
        };
        let Some(mut used) = there.pick(&data, &placement.ingredients, amount) else { return false };
        // `clampToMaxStackSize`.
        let fits = used.iter().map(|it| data.item(it).map_or(1, |it| i64::from(it.max_stack))).min();
        let fitting = fits.map_or(amount, |f| f.min(amount));
        if fitting != amount {
            let Some(fewer) = there.pick(&data, &placement.ingredients, fitting) else { return false };
            used = fewer;
        }
        self.recipe_clear_grid(i, inputs == [0], inputs);
        for (cell, index) in place_cells(grid, placement.shape.unwrap_or(grid), placement.cells.len()) {
            if let Some(ingredient) = placement.cells[cell]
                && let Some(&n) = inputs.get(index)
            {
                self.recipe_fill_slot(i, n, &used[ingredient], fitting as u32);
            }
        }
        true
    }

    /// `ServerPlaceRecipe.moveItemToGrid` until slot `n` has `count` more of `item`.
    fn recipe_fill_slot(&mut self, i: usize, n: usize, item: &str, mut count: u32) {
        while count > 0 {
            let there = self.menu_item(i, n);
            // `Inventory.findSlotMatchingCraftingIngredient`.
            let found = (0..36).find_map(|s| {
                let st = self.inv_get(i, s)?;
                let joins = there.as_ref().is_none_or(|t| t.same_kind(&st));
                (st.item == item && usable(&st) && joins).then_some((s, st))
            });
            let Some((s, st)) = found else { return };
            let taken = count.min(st.count);
            self.inv_set(i, s, Some(Stack { count: st.count - taken, ..st.clone() }));
            match there {
                // Items that join a stack tell its container nothing.
                Some(t) => self.slot_put(i, n, Some(Stack { count: t.count + taken, ..t })),
                None if self.menu(i).is_some_and(|m| m.kind == Kind::Furnace) => {
                    self.slot_set(i, n, Some(Stack { count: taken, ..st }));
                }
                // The result waits for `finishPlacingRecipe`.
                None => self.slot_put(i, n, Some(Stack { count: taken, ..st })),
            }
            count -= taken;
        }
    }

    /// `ServerPlaceRecipe.clearGrid`: back into the inventory, or dropped. A furnace gives its
    /// result too, but not its experience.
    fn recipe_clear_grid(&mut self, i: usize, furnace: bool, inputs: &[usize]) {
        let clear = if furnace { &[0, 2] } else { inputs };
        for &n in clear {
            if let Some(st) = self.menu_item(i, n) {
                self.player_place_back(i, st);
            }
            if furnace {
                self.slot_set(i, n, None);
            } else {
                self.slot_put(i, n, None);
            }
        }
    }

    /// `ServerPlaceRecipe.testClearGrid`: whether the inventory has room for what the menu holds.
    fn recipe_can_clear(&self, i: usize, inputs: &[usize]) -> bool {
        let free = (0..36).filter(|&s| self.inv_get(i, s).is_none()).count();
        let mut taken: Vec<Stack> = Vec::new();
        for st in inputs.iter().filter_map(|&n| self.menu_item(i, n)) {
            if self.inv_slot_with_room(i, &st).is_some() {
                continue;
            }
            // Only the item is compared here, not its components.
            let full = taken.len() >= free;
            match taken.iter_mut().find(|t| t.item == st.item && t.count != t.max && t.count + st.count <= t.max) {
                Some(t) => t.count += st.count,
                None if full => return false,
                None => taken.push(st),
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Contents, place_cells};

    /// `RecipePicker.findNewItemAssignmentPath`: coal gives up the ingredient that charcoal can
    /// fill too for the one that only takes coal.
    #[test]
    fn an_item_moves_on_when_another_can_take_its_place() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = rdk_core::data::GameData::from_json(&text).expect("game data");
        let (coal, charcoal) = ("minecraft:coal".to_string(), "minecraft:charcoal".to_string());
        let there = Contents(vec![(coal.clone(), 5), (charcoal.clone(), 3)]);
        let wanted = [vec![coal.clone(), charcoal.clone()], vec![coal.clone()]];
        assert_eq!(there.pick(&data, &wanted, 3), Some(vec![charcoal, coal.clone()]));
        // Two of each come from the coal alone.
        assert_eq!(there.pick(&data, &wanted, 2), Some(vec![coal.clone(), coal]));
        assert_eq!(there.pick(&data, &wanted, 4), None);
        assert_eq!(there.most(&data, &wanted), 3);
    }

    /// Worked out from `PlaceRecipeHelper`: one cell goes in the middle of a 3 by 3 grid, 2 by 2
    /// in its corner, and a row of three in the middle row.
    #[test]
    fn small_recipes_go_in_the_middle() {
        let at = |grid, size: (usize, usize)| -> Vec<usize> {
            place_cells(grid, size, size.0 * size.1).into_iter().map(|c| c.1).collect()
        };
        assert_eq!(at((3, 3), (1, 1)), [4]);
        assert_eq!(at((3, 3), (1, 2)), [1, 4]);
        assert_eq!(at((3, 3), (3, 1)), [3, 4, 5]);
        assert_eq!(at((3, 3), (2, 2)), [0, 1, 3, 4]);
        assert_eq!(at((2, 2), (1, 2)), [0, 2]);
        assert_eq!(at((2, 2), (1, 1)), [0]);
    }
}
