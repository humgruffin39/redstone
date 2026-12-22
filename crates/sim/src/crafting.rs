//! Crafting (`CraftingRecipe` and those that implement it): which recipe a grid matches, what that
//! makes and what stays behind, down to the components of the items.

use crate::Sim;
use crate::enchant::{enchantments_component, enchantments_in, set_enchantment_levels};
use crate::items::Grid;
use crate::loot::{DYE_DIFFUSE, apply_dyes, nbt_int, short};
use crate::mob::equipment::components;
use crate::mob::inventory::same_item_same_components;
use crate::workstation::MAP_POST_PROCESSING;
use crate::world::Stack;
use rdk_core::brewing::json_to_nbt;
use rdk_core::nbt::{Nbt, to_snbt};
use rdk_core::recipes::{Input, Recipe, RecipeKind};
use serde_json::Value;
use std::collections::HashMap;

/// `DyeColor.VALUES` with their `getFireworkColor`.
const FIREWORK_COLORS: [(&str, i32); 16] = [
    ("white", 15790320),
    ("orange", 15435844),
    ("magenta", 12801229),
    ("light_blue", 6719955),
    ("yellow", 14602026),
    ("lime", 4312372),
    ("pink", 14188952),
    ("gray", 4408131),
    ("light_gray", 11250603),
    ("cyan", 2651799),
    ("purple", 8073150),
    ("blue", 2437522),
    ("brown", 5320730),
    ("green", 3887386),
    ("red", 11743532),
    ("black", 1973019),
];

const DYED_COLOR: &str = "minecraft:dyed_color";
const EXPLOSION: &str = "minecraft:firework_explosion";
const PATTERNS: &str = "minecraft:banner_patterns";
const POTION: &str = "minecraft:potion_contents";
const BOOK: &str = "minecraft:written_book_content";
const MAX_DAMAGE: &str = "minecraft:max_damage";
const DAMAGE: &str = "minecraft:damage";
const MAP_ID: &str = "minecraft:map_id";

/// `CrafterBlock.RECIPE_CACHE`, one for all the crafters of a server: the last ten grids, whatever
/// the sizes of their stacks, and the recipe each was found to match. A grid met again takes the
/// recipe from here unasked, even where its stacks are of other sizes now.
#[derive(Clone, Default)]
pub(crate) struct RecipeCache(Vec<Entry>);

#[derive(Clone)]
struct Entry {
    width: usize,
    key: Vec<Option<Stack>>,
    /// The place among the data's recipes.
    recipe: Option<usize>,
}

const CACHE_SIZE: usize = 10;

impl RecipeCache {
    fn find(&self, width: usize, items: &[Option<&Stack>]) -> Option<usize> {
        self.0.iter().position(|e| {
            e.width == width
                && e.key.len() == items.len()
                && e.key.iter().zip(items).all(|(a, b)| match (a, b) {
                    (None, None) => true,
                    (Some(a), Some(b)) => same_item_same_components(a, b),
                    _ => false,
                })
        })
    }
}

/// `CraftingInput.ofPositioned`: the grid cut to what it holds, as its width and its cells.
fn cut(grid: &Grid) -> Option<(usize, Vec<Option<&Stack>>)> {
    let used = || (0..9).filter(|&i| grid[i].is_some());
    let (left, right) = (used().map(|i| i % 3).min()?, used().map(|i| i % 3).max()?);
    let (top, bottom) = (used().map(|i| i / 3).min()?, used().map(|i| i / 3).max()?);
    let cells = (top..=bottom).flat_map(|y| (left..=right).map(move |x| y * 3 + x));
    Some((right - left + 1, cells.map(|i| grid[i].as_ref()).collect()))
}

/// `DataComponentMap.set` on a stack's patch; `None` takes the component off.
fn put(st: &mut Stack, key: &str, v: Option<Nbt>) {
    let mut m = components(st);
    m.remove(key);
    m.remove(&format!("!{key}"));
    match v {
        Some(v) => m.insert(key.to_string(), v),
        None => m.insert(format!("!{key}"), Nbt::Compound(HashMap::new())),
    };
    st.components = Some(to_snbt(&Nbt::Compound(m)));
}

fn field(v: &Value, key: &str, or: i64) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(or)
}

/// `MinMaxBounds.Ints.matches`, of a number or a range with either end left out.
fn within(bounds: &Value, n: i64) -> bool {
    match bounds.as_i64() {
        Some(only) => n == only,
        None => field(bounds, "min", i64::MIN) <= n && n <= field(bounds, "max", i64::MAX),
    }
}

impl Sim {
    /// `RecipeMap.getRecipesFor(CRAFTING, input).findFirst()`, as its place among the data's
    /// recipes, or why the simulator cannot tell.
    pub(crate) fn crafting_recipe(&self, grid: &Grid) -> Result<Option<usize>, String> {
        let Some((width, items)) = cut(grid) else { return Ok(None) };
        for (k, r) in self.p.data.recipes.iter().enumerate() {
            if self.recipe_fits(r, width, &items)? {
                return Ok(Some(k));
            }
        }
        Ok(None)
    }

    /// What a grid makes and by which recipe (`Recipe.assemble`).
    pub(crate) fn craft(&self, grid: &Grid) -> Result<Option<(usize, Stack)>, String> {
        Ok(self.crafting_recipe(grid)?.and_then(|k| Some((k, self.assemble(k, grid)?))))
    }

    /// `CrafterBlock.getPotentialResults`: as [`Sim::crafting_recipe`], by way of the cache.
    pub(crate) fn crafter_recipe(&mut self, grid: &Grid) -> Result<Option<usize>, String> {
        let Some((width, items)) = cut(grid) else { return Ok(None) };
        let entry = match self.recipe_cache.find(width, &items) {
            Some(at) => self.recipe_cache.0.remove(at),
            None => {
                let key = items.iter().map(|c| c.cloned()).collect();
                Entry { width, key, recipe: self.crafting_recipe(grid)? }
            }
        };
        let recipe = entry.recipe;
        self.recipe_cache.0.insert(0, entry);
        self.recipe_cache.0.truncate(CACHE_SIZE);
        Ok(recipe)
    }

    /// `CrafterMenu.refreshRecipeResult`: what a crafter with this grid would make now. Looking at
    /// it does not refresh the cache, as the game does when a slot of an open menu changes.
    pub(crate) fn crafter_shows(&self, grid: &Grid) -> Option<Stack> {
        let (width, items) = cut(grid)?;
        let recipe = match self.recipe_cache.find(width, &items) {
            Some(at) => self.recipe_cache.0[at].recipe,
            None => self.crafting_recipe(grid).ok()?,
        };
        self.assemble(recipe?, grid)
    }

    /// `Recipe.matches` of one recipe.
    pub(crate) fn recipe_matches(&self, r: &Recipe, grid: &Grid) -> Result<bool, String> {
        cut(grid).map_or(Ok(false), |(width, items)| self.recipe_fits(r, width, &items))
    }

    /// `ItemStack.has`.
    fn has(&self, st: &Stack, key: &str) -> bool {
        self.whole_component(st, key).is_some()
    }

    /// How many patterns a banner or shield has.
    fn pattern_count(&self, st: &Stack) -> usize {
        match self.whole_component(st, PATTERNS) {
            Some(Nbt::List(l)) => l.len(),
            _ => 0,
        }
    }

    /// The place among `DyeColor.VALUES` of a stack's `DYE` component, white without one.
    fn dye_color(&self, st: &Stack) -> usize {
        self.dye_of(st).and_then(|c| FIREWORK_COLORS.iter().position(|f| f.0 == short(&c))).unwrap_or(0)
    }

    fn recipe_fits(&self, r: &Recipe, width: usize, items: &[Option<&Stack>]) -> Result<bool, String> {
        let (ty, v) = match &r.kind {
            RecipeKind::Special(ty, v) => (ty.as_str(), v),
            RecipeKind::Transmute { input, material, min, max, add_count } => {
                let data = &self.p.data;
                let (mut found, mut materials) = (None, 0);
                for st in items.iter().flatten() {
                    if data.takes(input, &st.item) {
                        if found.replace(*st).is_some() {
                            return Ok(false);
                        }
                    } else if data.takes(material, &st.item) {
                        materials += 1;
                    } else {
                        return Ok(false);
                    }
                }
                let Some(found) = found.filter(|_| (*min..=*max).contains(&materials)) else { return Ok(false) };
                if r.count + if *add_count { materials as u32 } else { 0 } != 1 {
                    return Ok(true);
                }
                let made = self.transmuted(r, found, 0);
                return Ok(made.is_some_and(|made| !same_item_same_components(&made, found)));
            }
            plain => {
                let ids: Vec<Option<&str>> = items.iter().map(|c| c.map(|st| st.item.as_str())).collect();
                let input = Input { width, items: &ids };
                return Ok(match plain {
                    RecipeKind::Shaped { width, height, cells } => {
                        self.p.data.fits_shape((*width, *height), cells, input)
                    }
                    RecipeKind::Shapeless(ings) => self.p.data.fits_shapeless(ings, input),
                    _ => false,
                });
            }
        };
        let is = |key: &str, st: &Stack| v.get(key).is_some_and(|wanted| self.stack_is(st, wanted));
        let is_dye = |st: &Stack| is("dye", st) && self.dye_of(st).is_some();
        let all = || items.iter().flatten().copied();
        let count = all().count();
        // A three by three of one ingredient around another.
        let around = |middle: &str| {
            width == 3
                && count == 9
                && items.iter().enumerate().all(|(i, st)| st.is_some_and(|st| is(if i == 4 { middle } else { "material" }, st)))
        };
        Ok(match ty {
            "crafting_dye" => {
                let (mut target, mut dyes) = (false, false);
                for st in all() {
                    if is("target", st) {
                        if std::mem::replace(&mut target, true) {
                            return Ok(false);
                        }
                    } else if is_dye(st) {
                        dyes = true;
                    } else {
                        return Ok(false);
                    }
                }
                target && dyes
            }
            "crafting_special_firework_star_fade" => {
                let (mut target, mut dyes) = (false, false);
                for st in all() {
                    if is_dye(st) {
                        dyes = true;
                    } else if !is("target", st) || std::mem::replace(&mut target, true) {
                        return Ok(false);
                    }
                }
                target && dyes
            }
            "crafting_imbue" => around("source"),
            "crafting_decorated_pot" => {
                let sides = [("back", 1), ("left", 3), ("right", 5), ("front", 7)];
                width == 3
                    && items.len() == 9
                    && count == 4
                    && sides.iter().all(|&(side, i)| items[i].is_some_and(|st| is(side, st)))
            }
            "crafting_special_bannerduplicate" => {
                if count != 2 {
                    return Ok(false);
                }
                // The color of a banner is that of its item.
                let color = all().next().map(|st| &st.item);
                let (mut target, mut source) = (false, false);
                for st in all() {
                    let patterns = self.pattern_count(st);
                    let seen = if patterns > 0 { &mut source } else { &mut target };
                    if !is("banner", st)
                        || !self.is_banner(st)
                        || color != Some(&st.item)
                        || patterns > 6
                        || std::mem::replace(seen, true)
                    {
                        return Ok(false);
                    }
                }
                source && target
            }
            "crafting_special_bookcloning" => {
                let (mut source, mut material) = (false, false);
                for st in all() {
                    if is("source", st) {
                        let Some(Nbt::Compound(book)) = self.whole_component(st, BOOK) else { return Ok(false) };
                        let generation = book.get("generation").and_then(nbt_int).unwrap_or(0).into();
                        let allowed = match v.get("allowed_generations") {
                            Some(bounds) => within(bounds, generation),
                            None => (0..=1).contains(&generation),
                        };
                        if !allowed || std::mem::replace(&mut source, true) {
                            return Ok(false);
                        }
                    } else if is("material", st) {
                        material = true;
                    } else {
                        return Ok(false);
                    }
                }
                source && material
            }
            "crafting_special_firework_rocket" => {
                let (mut shell, mut fuel) = (false, 0);
                for st in all() {
                    if is("shell", st) {
                        if std::mem::replace(&mut shell, true) {
                            return Ok(false);
                        }
                    } else if is("fuel", st) {
                        fuel += 1;
                    } else if !is("star", st) {
                        return Ok(false);
                    }
                }
                shell && (1..=3).contains(&fuel)
            }
            "crafting_special_firework_star" => {
                let (mut twinkle, mut trail, mut fuel, mut shape, mut dye) = (false, false, false, false, false);
                for st in all() {
                    let seen = if is("twinkle", st) {
                        &mut twinkle
                    } else if is("trail", st) {
                        &mut trail
                    } else if is("fuel", st) {
                        &mut fuel
                    } else if is_dye(st) {
                        dye = true;
                        continue;
                    } else if self.star_shape(v, st).is_some() {
                        &mut shape
                    } else {
                        return Ok(false);
                    };
                    if std::mem::replace(seen, true) {
                        return Ok(false);
                    }
                }
                fuel && dye
            }
            "crafting_special_mapextending" => {
                let Some(map) = all().find(|st| self.has(st, MAP_ID)).filter(|_| around("map")) else {
                    return Ok(false);
                };
                match self.map_data(map) {
                    Some(d) => d.scale < 4,
                    None => {
                        return Err(format!(
                            "{} may craft this, if the world has the map saved and it is not of the largest scale; \
                             the simulator does not have the world's saved maps",
                            r.id
                        ));
                    }
                }
            }
            "crafting_special_repairitem" => {
                let two: Vec<&Stack> = all().collect();
                two.len() == 2
                    && two[0].item == two[1].item
                    && two.iter().all(|st| st.count == 1 && self.has(st, MAX_DAMAGE) && self.has(st, DAMAGE))
            }
            "crafting_special_shielddecoration" => {
                let (mut target, mut banner) = (false, false);
                for st in all() {
                    let seen = if is("banner", st) && self.is_banner(st) {
                        &mut banner
                    } else if is("target", st) && (target || self.pattern_count(st) == 0) {
                        &mut target
                    } else {
                        return Ok(false);
                    };
                    if std::mem::replace(seen, true) {
                        return Ok(false);
                    }
                }
                target && banner
            }
            // A kind the simulator has not read may match anything.
            _ if ty.starts_with("crafting_") => {
                return Err(format!("{} may craft this; what {ty} does is not simulated", r.id));
            }
            // The rest are made at blocks of their own.
            _ => false,
        })
    }

    /// `FireworkStarRecipe.findShape`.
    fn star_shape<'a>(&self, v: &'a Value, st: &Stack) -> Option<&'a str> {
        let shapes = v.get("shapes")?.as_object()?;
        shapes.iter().find(|(_, wanted)| self.stack_is(st, wanted)).map(|(shape, _)| shape.as_str())
    }

    /// `ItemStackTemplate.apply(count, patch)`: `None` where `ItemStack.validateStrict` finds the
    /// stack wrong.
    fn of_template(&self, r: &Recipe, item: &str, count: u32, of: Option<&Stack>) -> Option<Stack> {
        let mut st = Stack { count, components: of.and_then(|st| st.components.clone()), ..self.stack_of(item) };
        for (key, v) in r.components.iter().filter_map(Value::as_object).flatten() {
            match key.strip_prefix('!') {
                Some(gone) => put(&mut st, &format!("minecraft:{}", short(gone)), None),
                None => put(&mut st, &format!("minecraft:{}", short(key)), Some(json_to_nbt(v))),
            }
        }
        let st = self.settle_stack(st);
        let held_fit = ["minecraft:container", "minecraft:bundle_contents", "minecraft:charged_projectiles"]
            .iter()
            .filter_map(|key| match self.whole_component(&st, key) {
                Some(Nbt::List(l)) => Some(l),
                _ => None,
            })
            .flatten()
            .filter_map(|t| match &t {
                Nbt::Compound(m) => self.stack_from_nbt(m.get("item").unwrap_or(&t)),
                _ => None,
            })
            .all(|held| held.count <= held.max);
        let wrong = st.count > st.max || st.max > 1 && self.has(&st, MAX_DAMAGE) || !held_fit;
        (!wrong).then_some(st)
    }

    /// `TransmuteRecipe.computeResult`.
    fn transmuted(&self, r: &Recipe, of: &Stack, more: u32) -> Option<Stack> {
        self.of_template(r, r.result.as_deref().unwrap_or(&of.item), r.count + more, Some(of))
    }

    /// `Recipe.assemble` of a grid that is taken to match: `None` is `ItemStack.EMPTY`.
    pub(crate) fn assemble(&self, recipe: usize, grid: &Grid) -> Option<Stack> {
        let r = &self.p.data.recipes[recipe];
        let (width, items) = cut(grid)?;
        let all = || items.iter().flatten().copied();
        let result = |of: Option<&Stack>| self.of_template(r, r.result.as_deref()?, r.count, of);
        let (ty, v) = match &r.kind {
            RecipeKind::Shaped { .. } | RecipeKind::Shapeless(_) => return result(None),
            RecipeKind::Transmute { input, material, add_count, .. } => {
                let data = &self.p.data;
                let of = all().find(|st| data.takes(input, &st.item))?;
                let material = |st: &&Stack| !data.takes(input, &st.item) && data.takes(material, &st.item);
                return self.transmuted(r, of, if *add_count { all().filter(material).count() as u32 } else { 0 });
            }
            RecipeKind::Special(ty, v) => (ty.as_str(), v),
        };
        let is = |key: &str, st: &Stack| v.get(key).is_some_and(|wanted| self.stack_is(st, wanted));
        let made = match ty {
            "crafting_dye" => {
                let mut targets = all().filter(|st| is("target", st));
                let target = targets.next()?;
                if targets.next().is_some() || all().any(|st| !is("target", st) && !is("dye", st)) {
                    return None;
                }
                let dyes: Vec<i32> =
                    all().filter(|st| !is("target", st)).map(|st| DYE_DIFFUSE[self.dye_color(st)]).collect();
                if dyes.is_empty() {
                    return None;
                }
                let before = self.whole_component(target, DYED_COLOR).as_ref().and_then(nbt_int);
                let mut made = result(Some(target))?;
                put(&mut made, DYED_COLOR, Some(Nbt::Int(apply_dyes(before, &dyes))));
                made
            }
            "crafting_special_firework_star_fade" => {
                let color = |st| Nbt::Int(FIREWORK_COLORS[self.dye_color(st)].1);
                let colors: Vec<Nbt> = all().filter(|st| is("dye", st)).map(color).collect();
                let target = all().filter(|st| !is("dye", st) && is("target", st)).next_back()?;
                if colors.is_empty() {
                    return None;
                }
                let mut made = result(Some(target))?;
                let mut explosion = match self.whole_component(&made, EXPLOSION) {
                    Some(Nbt::Compound(m)) => m,
                    _ => HashMap::from([("shape".to_string(), Nbt::String("small_ball".into()))]),
                };
                explosion.insert("fade_colors".into(), Nbt::List(colors));
                put(&mut made, EXPLOSION, Some(Nbt::Compound(explosion)));
                made
            }
            "crafting_imbue" => {
                let source = items.get(width + 1).copied().flatten()?;
                let mut made = result(None)?;
                put(&mut made, POTION, self.whole_component(source, POTION));
                made
            }
            "crafting_decorated_pot" => {
                let mut sides = HashMap::new();
                for (side, i) in [("back", 1), ("left", 3), ("right", 5), ("front", 7)] {
                    let Some(st) = items.get(i).copied().flatten() else { continue };
                    let mut m = HashMap::from([("id".to_string(), Nbt::String(st.item.clone()))]);
                    let own = components(st);
                    if !own.is_empty() {
                        m.insert("components".into(), Nbt::Compound(own));
                    }
                    sides.insert(side.to_string(), Nbt::Compound(m));
                }
                let mut pot = self.stack_of(r.result.as_deref()?);
                put(&mut pot, "minecraft:pot_decorations", Some(Nbt::Compound(sides)));
                return result(Some(&pot));
            }
            "crafting_special_bannerduplicate" => {
                return result(Some(all().find(|st| (1..=6).contains(&self.pattern_count(st)))?));
            }
            "crafting_special_bookcloning" => {
                let is_source = |st: &&Stack| is("source", st) && self.has(st, BOOK);
                let mut sources = all().filter(is_source);
                let source = sources.next()?;
                if sources.next().is_some() || all().any(|st| !is_source(&st) && !is("material", st)) {
                    return None;
                }
                let copies = all().count() as u32 - 1;
                let Some(Nbt::Compound(mut book)) = self.whole_component(source, BOOK) else { return None };
                let generation = book.get("generation").and_then(nbt_int).unwrap_or(0);
                book.insert("generation".into(), Nbt::Int(generation + 1));
                let mut made = self.of_template(r, r.result.as_deref()?, (r.count + copies).checked_sub(1)?, Some(source))?;
                put(&mut made, BOOK, Some(Nbt::Compound(book)));
                made
            }
            "crafting_special_firework_rocket" => {
                let fuel = all().filter(|st| is("fuel", st)).count() as i8;
                let stars = all().filter(|st| !is("fuel", st) && is("star", st));
                let explosions: Vec<Nbt> = stars.filter_map(|st| self.whole_component(st, EXPLOSION)).collect();
                let mut fireworks = HashMap::from([("flight_duration".to_string(), Nbt::Byte(fuel))]);
                if !explosions.is_empty() {
                    fireworks.insert("explosions".into(), Nbt::List(explosions));
                }
                let mut rocket = self.stack_of(r.result.as_deref()?);
                put(&mut rocket, "minecraft:fireworks", Some(Nbt::Compound(fireworks)));
                return result(Some(&rocket));
            }
            "crafting_special_firework_star" => {
                let (mut shape, mut twinkle, mut trail, mut colors) = ("small_ball", false, false, Vec::new());
                for st in all() {
                    if let Some(s) = self.star_shape(v, st) {
                        shape = s;
                    } else if is("twinkle", st) {
                        twinkle = true;
                    } else if is("trail", st) {
                        trail = true;
                    } else if is("dye", st) {
                        colors.push(Nbt::Int(FIREWORK_COLORS[self.dye_color(st)].1));
                    }
                }
                let mut explosion = HashMap::from([("shape".to_string(), Nbt::String(shape.into()))]);
                if !colors.is_empty() {
                    explosion.insert("colors".into(), Nbt::List(colors));
                }
                for (key, on) in [("has_trail", trail), ("has_twinkle", twinkle)] {
                    if on {
                        explosion.insert(key.into(), Nbt::Byte(1));
                    }
                }
                let mut made = result(None)?;
                put(&mut made, EXPLOSION, Some(Nbt::Compound(explosion)));
                made
            }
            "crafting_special_mapextending" => {
                let mut made = self.transmuted(r, all().find(|st| self.has(st, MAP_ID))?, 0)?;
                put(&mut made, MAP_POST_PROCESSING, Some(Nbt::String("scale".into())));
                made
            }
            "crafting_special_repairitem" => {
                // The cache may have found the recipe for smaller stacks than these.
                let (width, items) = cut(grid)?;
                if self.recipe_fits(r, width, &items) != Ok(true) {
                    return None;
                }
                let mut two = all();
                let (a, b) = (two.next()?, two.next()?);
                let most = self.max_damage(a).max(self.max_damage(b));
                let left = |st: &Stack| self.max_damage(st) - self.damage_value(st);
                let left = left(a) + left(b) + most * 5 / 100;
                let mut made = self.stack_of(&a.item);
                put(&mut made, MAX_DAMAGE, Some(Nbt::Int(most)));
                self.set_damage_value(&mut made, (most - left).max(0));
                let mut curses: HashMap<String, i32> = HashMap::new();
                for st in [a, b] {
                    for (id, level) in enchantments_in(st, enchantments_component(st)) {
                        if self.is_curse(&id) {
                            let have = curses.entry(id).or_default();
                            *have = level.max(*have);
                        }
                    }
                }
                if !curses.is_empty() {
                    set_enchantment_levels(&mut made, &curses.into_iter().collect::<Vec<_>>());
                }
                made
            }
            "crafting_special_shielddecoration" => {
                let is_banner = |st: &&Stack| is("banner", st) && self.is_banner(st);
                let banner = all().filter(is_banner).next_back()?;
                let target = all().filter(|st| !is_banner(st) && is("target", st)).next_back()?;
                let color = short(&banner.item).strip_suffix("_banner")?.to_string();
                let mut made = result(Some(target))?;
                put(&mut made, PATTERNS, self.whole_component(banner, PATTERNS));
                put(&mut made, "minecraft:base_color", Some(Nbt::String(color)));
                made
            }
            _ => return None,
        };
        Some(self.settle_stack(made))
    }

    /// `CraftingRecipe.getRemainingItems`, by the cells of the grid.
    pub(crate) fn remaining_items(&self, recipe: usize, grid: &Grid) -> Grid {
        let ty = match &self.p.data.recipes[recipe].kind {
            RecipeKind::Special(ty, _) => ty.as_str(),
            _ => "",
        };
        let mut left = Grid::default();
        for (k, st) in grid.iter().enumerate() {
            let Some(st) = st else { continue };
            left[k] = self.p.data.item(&st.item).and_then(|i| i.remainder.as_deref()).map(|id| self.stack_of(id));
            if left[k].is_some() {
                continue;
            }
            let copy = Some(Stack { count: 1, ..st.clone() });
            if ty == "crafting_special_bannerduplicate" && self.pattern_count(st) > 0 {
                left[k] = copy;
            } else if ty == "crafting_special_bookcloning" && self.has(st, BOOK) {
                left[k] = copy;
                break;
            }
        }
        left
    }
}
