//! The menus of blocks that work on items: `AnvilMenu`, `GrindstoneMenu`, `SmithingMenu`,
//! `StonecutterMenu`, `EnchantmentMenu`, `LoomMenu`, `CartographyTableMenu` and `BeaconMenu`. Each
//! keeps its own items and works out what it gives whenever they change.

use crate::Sim;
use crate::enchant::{Rng, enchantments_in, set_enchantment_levels, upgrade_enchantments};
use crate::living::component_removed;
use crate::loot::{component, remove_component, set_component};
use crate::menu::Kind;
use crate::mob::equipment::damageable;
use crate::mob::inventory::same_item_same_components;
use crate::vibration::center;
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::Nbt;
use rdk_core::recipes::{Recipe, RecipeKind};
use serde_json::Value;

/// What such a menu knows besides its items.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bench {
    /// `AnvilMenu`: `cost`, `repairItemCountCost`, `itemName` and `onlyRenaming`.
    cost: i32,
    repair_items: u32,
    name: Option<String>,
    only_renaming: bool,
    /// `EnchantmentMenu`: `costs`, the clues, and the seed its draws start from.
    costs: [i32; 3],
    clues: [Option<(String, i32)>; 3],
    seed: i32,
    /// The recipes or patterns to choose from, by id, and the one chosen.
    choices: Vec<String>,
    chosen: Option<usize>,
    /// `MerchantContainer`: `selectionHint`, and `activeOffer` by its place among the offers.
    pub(crate) hint: i32,
    pub(crate) offer: Option<usize>,
    /// `StonecutterMenu.input`: the item the recipes were listed for.
    input: Option<String>,
}

const STORED: &str = "minecraft:stored_enchantments";
const ENCHANTMENTS: &str = "minecraft:enchantments";
const REPAIR_COST: &str = "minecraft:repair_cost";
/// Saved as an int in the game, but no menu ever saves it.
pub(crate) const MAP_POST_PROCESSING: &str = "minecraft:map_post_processing";
const CUSTOM_NAME: &str = "minecraft:custom_name";
const MAX_REPAIR_COST: i64 = i32::MAX as i64;

/// `EnchantmentHelper.getEnchantmentsForCrafting`.
fn enchantments(st: &Stack) -> Vec<(String, i32)> {
    enchantments_in(st, if st.item == "minecraft:enchanted_book" { STORED } else { ENCHANTMENTS })
}

/// `EnchantmentHelper.hasAnyEnchantments`.
fn any_enchantments(st: &Stack) -> bool {
    !enchantments_in(st, ENCHANTMENTS).is_empty() || !enchantments_in(st, STORED).is_empty()
}

fn repair_cost(st: &Stack) -> i32 {
    match component(st, REPAIR_COST) {
        Some(Nbt::Int(n)) => n,
        _ => 0,
    }
}

/// `AnvilMenu.calculateIncreasedRepairCost`.
fn increased_repair_cost(base: i32) -> i32 {
    (base as i64 * 2 + 1).min(MAX_REPAIR_COST) as i32
}

/// `PatchedDataComponentMap.set`: a value that is the item's own leaves the patch.
fn tidy(st: &mut Stack) {
    for (key, own) in [("minecraft:damage", 0), (REPAIR_COST, 0)] {
        if matches!(component(st, key), Some(Nbt::Int(n)) if n == own) {
            remove_component(st, key);
        }
    }
    for key in [ENCHANTMENTS, STORED] {
        if component(st, key).is_some() && enchantments_in(st, key).is_empty() {
            remove_component(st, key);
        }
    }
}

/// `Component.getString` of a plain text component.
fn text(v: &Nbt) -> String {
    match v {
        Nbt::String(s) => s.clone(),
        Nbt::List(l) => l.iter().map(text).collect(),
        Nbt::Compound(m) => ["text", "extra"].iter().filter_map(|k| m.get(*k)).map(text).collect(),
        _ => String::new(),
    }
}

/// The title `ItemStack.getCustomName` gives a written book without a name of its own.
fn book_title(st: &Stack) -> Option<String> {
    let content = component(st, "minecraft:written_book_content")?;
    let title = match rdk_core::nbt::path(&content, &["title"])? {
        Nbt::String(title) => title.clone(),
        title => match rdk_core::nbt::path(title, &["raw"])? {
            Nbt::String(raw) => raw.clone(),
            _ => return None,
        },
    };
    (!title.trim().is_empty()).then_some(title)
}

/// The items whose `REPAIRABLE` tag has their material's name, as `ToolMaterial` and
/// `ArmorMaterials` give it, for game data without the component.
fn repair_tag(item: &str) -> Option<&'static str> {
    Some(match item.trim_start_matches("minecraft:") {
        "elytra" => "minecraft:phantom_membrane",
        "mace" => "minecraft:breeze_rod",
        "shield" => "#minecraft:wooden_tool_materials",
        "turtle_helmet" => "#minecraft:repairs_turtle_helmet",
        "wolf_armor" => "#minecraft:repairs_wolf_armor",
        id => {
            let (material, piece) = id.split_once('_')?;
            let armor = matches!(piece, "helmet" | "chestplate" | "leggings" | "boots");
            let tool = matches!(piece, "sword" | "shovel" | "pickaxe" | "axe" | "hoe" | "spear");
            match (material, armor, tool) {
                ("wooden", _, true) => "#minecraft:wooden_tool_materials",
                ("stone", _, true) => "#minecraft:stone_tool_materials",
                ("copper", _, true) => "#minecraft:copper_tool_materials",
                ("iron", _, true) => "#minecraft:iron_tool_materials",
                ("golden", _, true) => "#minecraft:gold_tool_materials",
                ("diamond", _, true) => "#minecraft:diamond_tool_materials",
                ("netherite", _, true) => "#minecraft:netherite_tool_materials",
                ("leather", true, _) => "#minecraft:repairs_leather_armor",
                ("copper", true, _) => "#minecraft:repairs_copper_armor",
                ("chainmail", true, _) => "#minecraft:repairs_chain_armor",
                ("iron", true, _) => "#minecraft:repairs_iron_armor",
                ("golden", true, _) => "#minecraft:repairs_gold_armor",
                ("diamond", true, _) => "#minecraft:repairs_diamond_armor",
                ("netherite", true, _) => "#minecraft:repairs_netherite_armor",
                _ => return None,
            }
        }
    })
}

/// `EnchantingTableBlock.BOOKSHELF_OFFSETS`.
fn bookshelf_offsets() -> impl Iterator<Item = (i32, i32, i32)> {
    (-2..=2)
        .flat_map(|z| (0..=1).flat_map(move |y| (-2..=2).map(move |x| (x, y, z))))
        .filter(|&(x, _, z): &(i32, i32, i32)| x.abs() == 2 || z.abs() == 2)
}

impl Sim {
    fn bench_menu(&mut self, i: usize) -> &mut Bench {
        &mut self.menu_mut(i).expect("a player").bench
    }

    /// `ItemStack.is` of an id or `#tag`, or of any of a list of them.
    pub(crate) fn stack_is(&self, st: &Stack, what: &Value) -> bool {
        match what {
            Value::String(s) => match s.strip_prefix('#') {
                Some(tag) => self.stack_tagged(st, tag),
                None => *s == st.item,
            },
            Value::Array(a) => a.iter().any(|w| self.stack_is(st, w)),
            _ => false,
        }
    }

    fn stack_tagged(&self, st: &Stack, tag: &str) -> bool {
        self.p.data.item(&st.item).is_some_and(|it| it.has_tag(tag))
    }

    /// `ItemStack.isValidRepairItem`.
    fn valid_repair_item(&self, st: &Stack, with: &Stack) -> bool {
        match self.item_component(st, "minecraft:repairable") {
            Some(v) => v.get("items").is_some_and(|items| self.stack_is(with, items)),
            None if self.p.data.has_component_defaults("minecraft:repairable") => false,
            None => repair_tag(&st.item).is_some_and(|t| self.stack_is(with, &Value::from(t))),
        }
    }

    /// What a new menu starts with.
    pub(crate) fn bench_opened(&mut self, i: usize) {
        if let Some(p) = self.player_state(i) {
            let seed = p.enchantment_seed;
            self.bench_menu(i).seed = seed;
        }
        match self.menu(i).map(|m| m.kind) {
            Some(Kind::Smithing) => self.note_no_recipes(i, "smithing_"),
            Some(Kind::Stonecutter) => self.note_no_recipes(i, "stonecutting"),
            Some(Kind::Anvil) => self.note_no_component(i, "minecraft:repairable", "what repairs an item is vanilla's"),
            Some(Kind::Loom) => {
                self.note_no_component(i, "minecraft:dye", "an item is the dye its id says");
                self.note_no_component(
                    i,
                    "minecraft:provides_banner_patterns",
                    "a banner pattern gives the patterns its id says",
                );
            }
            _ => {}
        }
    }

    /// `mayPlace` of the menu's own slot `n`.
    pub(crate) fn bench_may_place(&self, kind: Kind, n: usize, st: &Stack) -> bool {
        match (kind, n) {
            (Kind::Grindstone, _) => damageable(self, st) || any_enchantments(st),
            (Kind::Enchanting, 1) => st.item == "minecraft:lapis_lazuli",
            (Kind::Beacon, _) => self.stack_tagged(st, "minecraft:beacon_payment_items"),
            (Kind::Loom, 0) => self.is_banner(st),
            (Kind::Loom, 1) => self.stack_tagged(st, "minecraft:loom_dyes") && self.dye_of(st).is_some(),
            (Kind::Loom, _) => self.stack_tagged(st, "minecraft:loom_patterns") && self.patterns_of(st).is_some(),
            (Kind::Cartography, 0) => component(st, "minecraft:map_id").is_some(),
            (Kind::Cartography, _) => {
                matches!(st.item.as_str(), "minecraft:paper" | "minecraft:map" | "minecraft:glass_pane")
            }
            (Kind::Smithing, _) => {
                let part = ["template", "base", "addition"][n];
                self.smithing_recipes().any(|(_, v)| v.get(part).is_some_and(|w| self.stack_is(st, w)))
            }
            _ => true,
        }
    }

    /// `quickMoveStack` out of the inventory: the menu's own slots an item goes to, or none for one
    /// that only moves between the inventory's rows.
    pub(crate) fn bench_quick_move(&self, i: usize, kind: Kind, st: &Stack) -> Option<(usize, usize)> {
        let empty = |n: usize| self.menu_item(i, n).is_none();
        let fits = |n: usize| self.bench_may_place(kind, n, st);
        let one = |n: usize| (n, n + 1);
        match kind {
            Kind::Anvil => Some((0, 2)),
            Kind::Grindstone => (empty(0) || empty(1)).then_some((0, 2)),
            // `canMoveIntoInputSlots`.
            Kind::Smithing => (0..3).any(|n| fits(n) && empty(n)).then_some((0, 3)),
            Kind::Stonecutter => (!self.stonecutter_recipes(st).is_empty()).then_some((0, 1)),
            Kind::Beacon => (empty(0) && fits(0) && st.count == 1).then_some((0, 1)),
            Kind::Loom => (0..3).find(|&n| fits(n)).map(one),
            Kind::Cartography => (0..2).find(|&n| fits(n)).map(one),
            _ => None,
        }
    }

    /// The most items the menu's own slot `n` holds.
    pub(crate) fn bench_slot_max(kind: Kind, n: usize) -> u32 {
        if matches!((kind, n), (Kind::Enchanting, 0) | (Kind::Beacon, 0)) { 1 } else { 99 }
    }

    /// `mayPickup` of the result slot: an anvil's costs levels.
    pub(crate) fn bench_may_take_result(&self, i: usize) -> bool {
        if self.menu(i).is_some_and(|m| m.kind == Kind::Merchant) {
            return self.merchant_may_take(i);
        }
        let Some(m) = self.menu(i).filter(|m| m.kind == Kind::Anvil) else { return true };
        let level = self.player_state(i).map_or(0, |p| p.experience.level);
        (self.is_creative(i) || level >= m.bench.cost) && m.bench.cost > 0
    }

    /// `slotsChanged` of the menu's own container.
    pub(crate) fn bench_changed(&mut self, i: usize) {
        let Some(kind) = self.menu(i).map(|m| m.kind) else { return };
        match kind {
            Kind::Anvil => self.anvil_create_result(i),
            Kind::Grindstone => {
                let result = self.grindstone_result(self.menu_item(i, 0), self.menu_item(i, 1));
                self.set_menu_result(i, result);
            }
            Kind::Smithing => {
                let result = self.smithing_result(i);
                self.set_menu_result(i, result);
            }
            Kind::Stonecutter => self.stonecutter_changed(i),
            Kind::Enchanting => self.enchanting_changed(i),
            Kind::Loom => self.loom_changed(i),
            Kind::Cartography => self.cartography_changed(i),
            Kind::Merchant => self.merchant_update(i),
            _ => {}
        }
    }

    /// `onTake` of the menu's result slot.
    pub(crate) fn bench_result_taken(&mut self, i: usize) {
        if self.menu(i).is_some_and(|m| m.kind == Kind::Merchant) {
            return self.merchant_taken(i);
        }
        let Some((kind, pos)) = self.menu(i).and_then(|m| Some((m.kind, m.block?))) else { return };
        match kind {
            Kind::Anvil => self.anvil_taken(i, pos),
            Kind::Grindstone => {
                let amount: i32 =
                    (0..2).filter_map(|n| self.menu_item(i, n)).map(|st| self.grindstone_experience(&st)).sum();
                if amount > 0 {
                    let half = (amount + 1) / 2;
                    // RANDOM: the level's generator draws up to half the experience on top.
                    let amount = half + self.random.next_int(half);
                    self.chance(pos, "a grindstone gives experience by chance");
                    self.award_experience(center(pos), amount);
                }
                self.slot_set(i, 0, None);
                self.slot_set(i, 1, None);
            }
            Kind::Smithing => {
                self.learn_used_recipe(i, self.smithing_recipe(i).map(|r| r.id.clone()));
                for n in 0..3 {
                    if let Some(mut st) = self.menu_item(i, n) {
                        st.count -= 1;
                        self.slot_set(i, n, Some(st));
                    }
                }
            }
            Kind::Stonecutter => {
                let b = self.bench_menu(i);
                let recipe = b.chosen.and_then(|n| b.choices.get(n)).cloned();
                self.learn_used_recipe(i, recipe);
                if self.slot_remove(i, 0, 1).is_some() {
                    self.stonecutter_result(i);
                }
            }
            Kind::Loom => {
                self.slot_remove(i, 0, 1);
                self.slot_remove(i, 1, 1);
                if self.menu_item(i, 0).is_none() || self.menu_item(i, 1).is_none() {
                    self.bench_menu(i).chosen = None;
                }
            }
            Kind::Cartography => {
                self.slot_remove(i, 0, 1);
                self.slot_remove(i, 1, 1);
            }
            _ => {}
        }
    }

    /// `RecipeCraftingHolder.awardUsedRecipes`.
    fn learn_used_recipe(&mut self, i: usize, recipe: Option<String>) {
        let uid = self.entities[i].uid;
        self.change_recipes(uid, recipe.as_slice(), true);
    }

    /// `clickMenuButton`.
    pub(crate) fn bench_button(&mut self, i: usize, id: i32) -> bool {
        let Some(kind) = self.menu(i).map(|m| m.kind) else { return false };
        let chosen = usize::try_from(id).ok().filter(|&n| n < self.bench_menu(i).choices.len());
        match kind {
            Kind::Enchanting => (0..3).contains(&id) && self.enchant(i, id as usize),
            Kind::Stonecutter => {
                if self.bench_menu(i).chosen.map_or(-1, |n| n as i32) == id {
                    return false;
                }
                if chosen.is_some() {
                    self.bench_menu(i).chosen = chosen;
                    self.stonecutter_result(i);
                }
                true
            }
            Kind::Loom => {
                let Some(n) = chosen else { return false };
                self.bench_menu(i).chosen = chosen;
                let pattern = self.bench_menu(i).choices[n].clone();
                self.loom_result(i, &pattern);
                true
            }
            _ => false,
        }
    }

    // The anvil.

    /// Names what is in player `player`'s open anvil, or with nothing takes its name off. Whether
    /// the name changed. Mirrors `AnvilMenu.setItemName`.
    pub fn player_rename_item(&mut self, player: u64, name: &str) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        if self.menu(i).is_none_or(|m| m.kind != Kind::Anvil) || !self.menu_still_valid(i) {
            return false;
        }
        // `StringUtil.filterText`.
        let name: String = name.chars().filter(|&c| c != '\u{a7}' && c >= ' ' && c != '\u{7f}').collect();
        if name.encode_utf16().count() > 50 || self.bench_menu(i).name.as_ref() == Some(&name) {
            return false;
        }
        self.bench_menu(i).name = Some(name);
        self.anvil_create_result(i);
        true
    }

    /// The levels player `player`'s open anvil asks for (`getCost`).
    pub fn player_anvil_cost(&self, player: u64) -> i32 {
        self.index_of(player).and_then(|i| self.menu(i)).map_or(0, |m| m.bench.cost)
    }

    /// `AnvilMenu.createResult`.
    fn anvil_create_result(&mut self, i: usize) {
        let b = self.bench_menu(i);
        b.only_renaming = false;
        b.cost = 1;
        let name = b.name.clone().filter(|n| !n.chars().all(char::is_whitespace));
        let Some(input) = self.menu_item(i, 0) else {
            self.bench_menu(i).cost = 0;
            return self.set_menu_result(i, None);
        };
        self.bench_menu(i).repair_items = 0;
        let addition = self.menu_item(i, 1);
        let mut result = input.clone();
        let mut price: i32 = 0;
        if let Some(addition) = &addition {
            let Some(added) = self.anvil_combine(i, &input, addition, &mut result) else {
                self.bench_menu(i).cost = 0;
                return self.set_menu_result(i, None);
            };
            price = added;
        }
        let mut naming = 0;
        let custom_name = component(&input, CUSTOM_NAME).map(|n| text(&n));
        let own_name = custom_name.clone().or_else(|| book_title(&input));
        match name {
            Some(name) if own_name.as_ref() != Some(&name) => {
                let same = own_name.is_none() && self.is_own_name(i, &input, &name);
                if !same {
                    naming = 1;
                    set_component(&mut result, CUSTOM_NAME, Nbt::String(name));
                }
            }
            None if custom_name.is_some() => {
                naming = 1;
                remove_component(&mut result, CUSTOM_NAME);
            }
            _ => {}
        }
        price += naming;
        let added_cost = addition.as_ref().map_or(0, repair_cost);
        let tax = repair_cost(&input) as i64 + added_cost as i64;
        let mut cost = if price <= 0 { 0 } else { (tax + price as i64).clamp(0, MAX_REPAIR_COST) as i32 };
        let only_renaming = naming == price && naming > 0;
        if only_renaming && cost >= 40 {
            cost = 39;
        }
        let b = self.bench_menu(i);
        b.cost = cost;
        b.only_renaming = only_renaming;
        if price <= 0 || cost >= 40 && !self.is_creative(i) {
            return self.set_menu_result(i, None);
        }
        let mut base = repair_cost(&result).max(added_cost);
        if !only_renaming {
            base = increased_repair_cost(base);
        }
        set_component(&mut result, REPAIR_COST, Nbt::Int(base));
        tidy(&mut result);
        self.set_menu_result(i, Some(result));
    }

    /// The part of `createResult` that repairs `result` with `addition` or gives it its
    /// enchantments: the price, or none if the two do not go together.
    fn anvil_combine(&mut self, i: usize, input: &Stack, addition: &Stack, result: &mut Stack) -> Option<i32> {
        let mut price = 0;
        // Every enchanted book has the component, an empty one too.
        let using_book = addition.item == "minecraft:enchanted_book" || component(addition, STORED).is_some();
        let (wears, most) = (damageable(self, result), self.max_damage(result));
        if wears && self.valid_repair_item(input, addition) {
            let mut repair = self.damage_value(result).min(most / 4);
            if repair <= 0 {
                return None;
            }
            let mut count = 0;
            while repair > 0 && count < addition.count {
                let damage = self.damage_value(result) - repair;
                self.set_damage_value(result, damage);
                price += 1;
                repair = damage.min(most / 4);
                count += 1;
            }
            self.bench_menu(i).repair_items = count;
            return Some(price);
        }
        if !using_book && (result.item != addition.item || !wears) {
            return None;
        }
        if wears && !using_book {
            let left = most - self.damage_value(input);
            let added = self.max_damage(addition) - self.damage_value(addition) + most * 12 / 100;
            let damage = (most - (left + added)).max(0);
            if damage < self.damage_value(result) {
                self.set_damage_value(result, damage);
                price += 2;
            }
        }
        let mut have = enchantments(result);
        let (mut any_fits, mut any_does_not) = (false, false);
        let creative = self.is_creative(i);
        let data = self.p.data.clone();
        for (id, level) in enchantments(addition) {
            let Some(e) = data.enchantments.get(&id) else { continue };
            let current = have.iter().find(|h| h.0 == id).map_or(0, |h| h.1);
            let level = if current == level { level + 1 } else { level.max(current) };
            let mut fits =
                creative || input.item == "minecraft:enchanted_book" || self.ench_supported_item(&id, &input.item);
            for (other, _) in have.iter().filter(|h| h.0 != id) {
                if !data.enchantments.compatible(&id, other) {
                    fits = false;
                    price += 1;
                }
            }
            if !fits {
                any_does_not = true;
                continue;
            }
            any_fits = true;
            let level = level.min(e.max_level);
            match have.iter_mut().find(|h| h.0 == id) {
                Some(h) => h.1 = level,
                None => have.push((id, level)),
            }
            let fee = if using_book { (e.anvil_cost / 2).max(1) } else { e.anvil_cost };
            price += fee * level;
            if input.count > 1 {
                price = 40;
            }
        }
        if any_does_not && !any_fits {
            return None;
        }
        set_enchantment_levels(result, &have);
        Some(price)
    }

    /// `ItemStack.getItemName`, or nothing where the simulator cannot tell.
    pub(crate) fn own_name(&self, st: &Stack) -> Option<String> {
        if let Some((key, with)) = self.component_name_key(st) {
            let names = &self.p.data.component_names;
            // A key without a translation is its own text.
            let text = names.get(&key).cloned().or_else(|| (!names.is_empty()).then_some(key))?;
            return Some(match with {
                Some(name) => text.replacen("%1$s", &name, 1).replacen("%s", &name, 1),
                None => text,
            });
        }
        if let Some(own) = component(st, "minecraft:item_name") {
            return Some(text(&own));
        }
        self.p.data.item(&st.item)?.name.clone()
    }

    /// The translation key that `Item.getName` of a potion, a tipped arrow, a player's head, a
    /// shield or a compass takes from its component, with what goes in it. None without one, where
    /// the item goes by its `ITEM_NAME`.
    fn component_name_key(&self, st: &Stack) -> Option<(String, Option<String>)> {
        let id = st.item.strip_prefix("minecraft:")?;
        let word = |v: Option<&Nbt>| match v {
            Some(Nbt::String(s)) => Some(s.to_string()),
            _ => None,
        };
        match id {
            "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow" => {
                let named = component(st, "minecraft:item_name").is_some();
                if component(st, "!minecraft:potion_contents").is_some() {
                    return (!named).then(|| (format!("item.minecraft.{id}"), None));
                }
                // The item's own has no potion, and the game data has that name as the item's.
                let contents = component(st, "minecraft:potion_contents")
                    .or_else(|| named.then(|| Nbt::Compound(Default::default())))?;
                let (custom, potion) = match &contents {
                    Nbt::Compound(m) => (word(m.get("custom_name")), word(m.get("potion"))),
                    other => (None, word(Some(other))),
                };
                let potion = potion.map(|p| if p.contains(':') { p } else { format!("minecraft:{p}") });
                let suffix = match (custom, potion) {
                    (Some(name), _) => name,
                    (None, Some(p)) => {
                        self.p.data.potion_names.get(&p).cloned().unwrap_or_else(|| p.replacen("minecraft:", "", 1))
                    }
                    (None, None) => "empty".to_string(),
                };
                Some((format!("item.minecraft.{id}.effect.{suffix}"), None))
            }
            "player_head" => {
                let name = match component(st, "minecraft:profile")? {
                    Nbt::Compound(m) => word(m.get("name")),
                    other => word(Some(&other)),
                };
                Some(("block.minecraft.player_head.named".to_string(), Some(name?)))
            }
            "shield" => {
                let color = word(component(st, "minecraft:base_color").as_ref())?;
                Some((format!("item.minecraft.shield.{color}"), None))
            }
            "compass" => {
                component(st, "minecraft:lodestone_tracker")?;
                Some(("item.minecraft.lodestone_compass".to_string(), None))
            }
            _ => None,
        }
    }

    /// Whether `name` is what a stack without a custom name is called (`getHoverName`). Noted
    /// where game data without the names leaves the simulator unable to tell.
    fn is_own_name(&mut self, i: usize, st: &Stack, name: &str) -> bool {
        if let Some(own) = self.own_name(st) {
            return own == name;
        }
        let id = st.item.split(':').next_back().unwrap_or("").replace('_', " ");
        if self.component_name_key(st).is_some() || id.eq_ignore_ascii_case(name) {
            let at = self.entities[i].block_pos();
            self.note(at, "an anvil may take this name for the item's own, which the simulator cannot tell");
        }
        false
    }

    /// Notes game data dumped without the recipes of the kind a menu makes things by.
    fn note_no_recipes(&mut self, i: usize, kind: &str) {
        let has = |r: &rdk_core::recipes::Recipe| matches!(&r.kind, RecipeKind::Special(ty, _) if ty.starts_with(kind));
        if !self.p.data.recipes.iter().any(has) {
            let at = self.entities[i].block_pos();
            self.note(at, format!("the game data has no {} recipes, so nothing is made", kind.trim_end_matches('_')));
        }
    }

    /// Notes that no item's own `key` component is in the game data, and what is taken instead.
    fn note_no_component(&mut self, i: usize, key: &str, instead: &str) {
        if !self.p.data.has_component_defaults(key) {
            let at = self.entities[i].block_pos();
            self.note(at, format!("the game data has no `{key}` components, so {instead}; dump the data again"));
        }
    }

    /// `AnvilMenu.onTake`.
    fn anvil_taken(&mut self, i: usize, pos: Pos) {
        let creative = self.is_creative(i);
        let b = self.bench_menu(i);
        let (cost, repair_items, only_renaming) = (b.cost, b.repair_items, b.only_renaming);
        if !creative && let Some(p) = self.living_mut(i).player.as_mut() {
            p.experience.give_levels(-cost);
        }
        if repair_items > 0 {
            let left = self.menu_item(i, 1).filter(|a| a.count > repair_items);
            self.slot_set(i, 1, left.map(|a| Stack { count: a.count - repair_items, ..a }));
        } else if !only_renaming {
            self.slot_set(i, 1, None);
        }
        self.slot_set(i, 0, None);
        let s = self.get(pos);
        if creative || !self.has_tag_of(s, "minecraft:anvil") {
            return;
        }
        self.chance(pos, "an anvil wears by chance when used");
        // RANDOM: the player's generator wears the anvil 12 times in 100.
        if self.entities[i].random.next_float() >= 0.12 {
            return;
        }
        match self.anvil_damage(s) {
            Some(worn) => _ = self.set_block(pos, worn, crate::level::flag::CLIENTS),
            None => _ = self.remove_block(pos, false),
        }
    }

    // The grindstone.

    /// `GrindstoneMenu.computeResult`.
    fn grindstone_result(&self, input: Option<Stack>, additional: Option<Stack>) -> Option<Stack> {
        match (input, additional) {
            (Some(a), Some(b)) if a.count <= 1 && b.count <= 1 => self.grindstone_merge(&a, &b),
            (Some(st), None) | (None, Some(st)) if st.count <= 1 && any_enchantments(&st) => {
                Some(self.without_enchantments(st))
            }
            _ => None,
        }
    }

    /// `mergeItems`.
    fn grindstone_merge(&self, a: &Stack, b: &Stack) -> Option<Stack> {
        if a.item != b.item {
            return None;
        }
        let (most_a, most_b) = (self.max_damage(a), self.max_damage(b));
        let most = most_a.max(most_b);
        let left = most_a - self.damage_value(a) + most_b - self.damage_value(b) + most * 5 / 100;
        let mut out = Stack { count: 1, ..a.clone() };
        if damageable(self, a) {
            if most != self.p.data.item(&a.item).map_or(0, |it| it.max_damage) {
                set_component(&mut out, "minecraft:max_damage", Nbt::Int(most));
            }
            self.set_damage_value(&mut out, (most - left).max(0));
        } else {
            if a.max < 2 || !same_item_same_components(a, b) {
                return None;
            }
            out.count = 2;
        }
        let have = enchantments(&out);
        let adds: Vec<_> = enchantments(b)
            .into_iter()
            .filter(|(id, _)| !self.is_curse(id) || !have.iter().any(|h| h.0 == *id))
            .collect();
        upgrade_enchantments(&mut out, &adds);
        Some(self.without_enchantments(out))
    }

    pub(crate) fn is_curse(&self, id: &str) -> bool {
        self.p.data.enchantments.tag("minecraft:curse").iter().any(|c| c == id)
    }

    /// `removeNonCursesFrom`.
    fn without_enchantments(&self, mut st: Stack) -> Stack {
        let all = enchantments(&st);
        let curses = all.iter().filter(|e| self.is_curse(&e.0)).count();
        let gone: Vec<_> = all.into_iter().filter(|e| !self.is_curse(&e.0)).map(|e| (e.0, 0)).collect();
        set_enchantment_levels(&mut st, &gone);
        let cost = (0..curses).fold(0, |cost, _| increased_repair_cost(cost));
        set_component(&mut st, REPAIR_COST, Nbt::Int(cost));
        tidy(&mut st);
        if st.item == "minecraft:enchanted_book" && curses == 0 {
            st = Stack { count: st.count, components: st.components, ..self.held("minecraft:book") };
        }
        st
    }

    /// `getExperienceFromItem`.
    fn grindstone_experience(&self, st: &Stack) -> i32 {
        enchantments(st)
            .iter()
            .filter(|(id, _)| !self.is_curse(id))
            .filter_map(|(id, level)| Some(self.p.data.enchantments.get(id)?.min_cost(*level)))
            .sum()
    }

    // The smithing table and the stonecutter.

    fn smithing_recipes(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.p.data.recipes.iter().filter_map(|r| match &r.kind {
            RecipeKind::Special(ty, v) if ty.starts_with("smithing_") => Some((ty.as_str(), v)),
            _ => None,
        })
    }

    /// The first smithing recipe the inputs fit.
    fn smithing_recipe(&self, i: usize) -> Option<&Recipe> {
        let input = [0, 1, 2].map(|n| self.menu_item(i, n));
        let fits = |v: &Value| {
            ["template", "base", "addition"].iter().zip(&input).all(|(part, st)| match (v.get(*part), st) {
                (Some(w), Some(st)) => self.stack_is(st, w),
                (None, None) => true,
                _ => false,
            })
        };
        self.p.data.recipes.iter().find(
            |r| matches!(&r.kind, RecipeKind::Special(ty, v) if ty.starts_with("smithing_") && fits(v)),
        )
    }

    /// `SmithingMenu.createResult`.
    fn smithing_result(&mut self, i: usize) -> Option<Stack> {
        let input = [0, 1, 2].map(|n| self.menu_item(i, n));
        let RecipeKind::Special(ty, recipe) = self.smithing_recipe(i)?.kind.clone() else { return None };
        let base = input[1].clone()?;
        if ty == "smithing_transform" {
            let result = recipe.get("result")?;
            let id = result.as_str().or_else(|| result.get("id")?.as_str())?;
            let count = result.get("count").and_then(Value::as_u64).unwrap_or(1) as u32;
            return Some(self.settle_stack(Stack { count, components: base.components, ..self.held(id) }));
        }
        let material = self.item_component(input[2].as_ref()?, "minecraft:provides_trim_material");
        let (Some(Value::String(material)), Some(Value::String(pattern))) = (material, recipe.get("pattern")) else {
            let at = self.entities[i].block_pos();
            self.note(at, "the game data does not say which trim material the item gives");
            return None;
        };
        let trim = [("material", material), ("pattern", pattern.clone())];
        let trim = Nbt::Compound(trim.into_iter().map(|(k, v)| (k.to_string(), Nbt::String(v))).collect());
        if component(&base, "minecraft:trim").as_ref() == Some(&trim) {
            return None;
        }
        let mut out = Stack { count: 1, ..base };
        set_component(&mut out, "minecraft:trim", trim);
        Some(out)
    }

    /// The ids of the stonecutting recipes that take `st`, in the game's order.
    pub(crate) fn stonecutter_recipes(&self, st: &Stack) -> Vec<String> {
        let takes = |v: &Value| v.get("ingredient").is_some_and(|w| self.stack_is(st, w));
        self.p
            .data
            .recipes
            .iter()
            .filter(|r| matches!(&r.kind, RecipeKind::Special(ty, v) if ty == "stonecutting" && takes(v)))
            .map(|r| r.id.clone())
            .collect()
    }

    /// `StonecutterMenu.slotsChanged`: another item lists its recipes afresh.
    fn stonecutter_changed(&mut self, i: usize) {
        let input = self.menu_item(i, 0);
        let item = input.as_ref().map(|st| st.item.clone());
        if self.bench_menu(i).input == item {
            return;
        }
        let choices = input.map_or_else(Vec::new, |st| self.stonecutter_recipes(&st));
        let b = self.bench_menu(i);
        (b.input, b.choices, b.chosen) = (item, choices, None);
        self.set_menu_result(i, None);
    }

    /// `StonecutterMenu.setupResultSlot`.
    fn stonecutter_result(&mut self, i: usize) {
        let b = self.bench_menu(i);
        let id = b.chosen.and_then(|n| b.choices.get(n)).cloned();
        let recipe = self.p.data.recipes.iter().find(|r| Some(&r.id) == id.as_ref());
        let made = recipe.and_then(|r| Some((r.result.clone()?, r.count)));
        let result = made.map(|(item, count)| Stack { count, ..self.held(&item) });
        self.set_menu_result(i, result);
    }

    // The enchanting table.

    /// The levels each of the three offers of player `player`'s enchanting table asks for, 0 for
    /// none, with the enchantment it shows.
    pub fn player_enchanting_offers(&self, player: u64) -> [(i32, Option<(String, i32)>); 3] {
        let bench = self.index_of(player).and_then(|i| self.menu(i)).map(|m| &m.bench);
        std::array::from_fn(|n| bench.map_or((0, None), |b| (b.costs[n], b.clues[n].clone())))
    }

    /// `EnchantmentMenu.slotsChanged`.
    fn enchanting_changed(&mut self, i: usize) {
        let Some(pos) = self.menu(i).and_then(|m| m.block) else { return };
        let b = self.bench_menu(i);
        (b.costs, b.clues) = ([0; 3], [None, None, None]);
        let seed = b.seed;
        let Some(st) = self.menu_item(i, 0) else { return };
        // `ItemStack.isEnchantable`.
        if self.p.data.item(&st.item).is_none_or(|it| it.enchantable <= 0)
            || !enchantments_in(&st, ENCHANTMENTS).is_empty()
        {
            return;
        }
        let shelves = bookshelf_offsets()
            .filter(|&(x, y, z)| {
                let at = |x, y, z| self.get(Pos::new(pos.x + x, pos.y + y, pos.z + z));
                self.has_tag_of(at(x, y, z), "minecraft:enchantment_power_provider")
                    && self.has_tag_of(at(x / 2, y, z / 2), "minecraft:enchantment_power_transmitter")
            })
            .count() as i32;
        self.loot_seeded = crate::random::LegacyRandom::new(seed as i64);
        let costs: [i32; 3] = std::array::from_fn(|n| {
            // `EnchantmentHelper.getEnchantmentCost`.
            let shelves = shelves.min(15);
            let selected =
                self.loot_seeded.next_int(8) + 1 + (shelves >> 1) + self.loot_seeded.next_int(shelves + 1);
            let cost = match n {
                0 => (selected / 3).max(1),
                1 => selected * 2 / 3 + 1,
                _ => selected.max(shelves * 2),
            };
            if cost < n as i32 + 1 { 0 } else { cost }
        });
        self.bench_menu(i).costs = costs;
        for (n, &cost) in costs.iter().enumerate() {
            if cost > 0 {
                let list = self.enchanting_list(seed, &st, n, cost);
                if !list.is_empty() {
                    let shown = self.loot_seeded.next_int(list.len() as i32) as usize;
                    self.bench_menu(i).clues[n] = Some(list[shown].clone());
                }
            }
        }
    }

    /// `getEnchantmentList`: what offer `n` adds, from a generator seeded for it.
    fn enchanting_list(&mut self, seed: i32, st: &Stack, n: usize, cost: i32) -> Vec<(String, i32)> {
        self.loot_seeded = crate::random::LegacyRandom::new(seed.wrapping_add(n as i32) as i64);
        let source = self.p.data.enchantments.tag("minecraft:in_enchanting_table").to_vec();
        let mut list = self.ench_select(Rng::Seeded, st, cost, &source);
        if st.item == "minecraft:book" && list.len() > 1 {
            let gone = self.loot_seeded.next_int(list.len() as i32) as usize;
            list.remove(gone);
        }
        list
    }

    /// `EnchantmentMenu.clickMenuButton`.
    fn enchant(&mut self, i: usize, n: usize) -> bool {
        let (item, lapis) = (self.menu_item(i, 0), self.menu_item(i, 1));
        let creative = self.is_creative(i);
        let level = self.player_state(i).map_or(0, |p| p.experience.level);
        let price = n as i32 + 1;
        let (seed, cost) = (self.bench_menu(i).seed, self.bench_menu(i).costs[n]);
        if !creative && lapis.as_ref().is_none_or(|l| (l.count as i32) < price) {
            return false;
        }
        let Some(mut item) = item.filter(|_| cost > 0 && (creative || level >= price && level >= cost)) else {
            return false;
        };
        let adds = self.enchanting_list(seed, &item, n, cost);
        if adds.is_empty() {
            return true;
        }
        // `Player.onEnchantmentPerformed`.
        // RANDOM: the player's generator draws the seed of its next offers.
        let seed = self.entities[i].random.next_int_any();
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.experience.give_levels(-price);
            p.enchantment_seed = seed;
        }
        self.chance(self.entities[i].block_pos(), "the next enchantments an enchanting table offers come by chance");
        if item.item == "minecraft:book" {
            item = Stack { count: item.count, components: item.components, ..self.held("minecraft:enchanted_book") };
        }
        upgrade_enchantments(&mut item, &adds);
        self.slot_put(i, 0, Some(item));
        if !creative && let Some(l) = lapis {
            self.slot_put(i, 1, Some(Stack { count: l.count - price as u32, ..l }));
        }
        self.bench_menu(i).seed = seed;
        self.enchanting_changed(i);
        // RANDOM: the sound's pitch.
        self.random.next_float();
        true
    }

    // The loom.

    pub(crate) fn is_banner(&self, st: &Stack) -> bool {
        let block = self.p.data.item(&st.item).and_then(|it| it.block.as_deref());
        block.and_then(|b| self.p.data.block(b)).is_some_and(|b| b.is_a("AbstractBannerBlock"))
    }

    /// The `DYE` component: the color of a dye.
    pub(crate) fn dye_of(&self, st: &Stack) -> Option<String> {
        match self.item_component(st, "minecraft:dye") {
            Some(Value::String(color)) => Some(color),
            _ if component_removed(st, "minecraft:dye") => None,
            _ if self.p.data.has_component_defaults("minecraft:dye") => None,
            _ => st.item.strip_prefix("minecraft:")?.strip_suffix("_dye").map(str::to_string),
        }
    }

    /// The `PROVIDES_BANNER_PATTERNS` component: a tag, by default the one named after the item.
    fn patterns_of(&self, st: &Stack) -> Option<Value> {
        let own = self.item_component(st, "minecraft:provides_banner_patterns");
        if own.is_some() || self.p.data.has_component_defaults("minecraft:provides_banner_patterns") {
            return own;
        }
        let name = st.item.strip_prefix("minecraft:")?.strip_suffix("_banner_pattern")?;
        Some(Value::from(format!("#minecraft:pattern_item/{name}")))
    }

    /// `LoomMenu.slotsChanged`.
    fn loom_changed(&mut self, i: usize) {
        let [banner, dye, item] = [0, 1, 2].map(|n| self.menu_item(i, n));
        let b = self.bench_menu(i);
        let before = b.chosen.and_then(|n| b.choices.get(n)).cloned();
        let (Some(banner), Some(_)) = (banner, dye) else {
            (b.choices, b.chosen) = (Vec::new(), None);
            return self.set_menu_result(i, None);
        };
        let patterns = match &item {
            None => Some(Value::from("#minecraft:no_item_required")),
            Some(st) => self.patterns_of(st),
        };
        let choices = self.holder_list(patterns.as_ref(), "minecraft:banner_pattern");
        if choices.is_empty() {
            let at = self.entities[i].block_pos();
            self.note(at, "the game data has no banner patterns, so the loom offers none");
        }
        let chosen = match before {
            _ if choices.len() == 1 => Some(0),
            Some(p) => choices.iter().position(|c| *c == p),
            None => None,
        };
        let pattern = chosen.map(|n| choices[n].clone());
        let b = self.bench_menu(i);
        (b.choices, b.chosen) = (choices, chosen);
        let layers = match component(&banner, "minecraft:banner_patterns") {
            Some(Nbt::List(l)) => l.len(),
            _ => 0,
        };
        match pattern {
            Some(p) if layers < 6 => self.loom_result(i, &p),
            _ => {
                if pattern.is_some() {
                    self.bench_menu(i).chosen = None;
                }
                self.set_menu_result(i, None);
            }
        }
    }

    /// `LoomMenu.setupResultSlot`.
    fn loom_result(&mut self, i: usize, pattern: &str) {
        let (banner, dye) = (self.menu_item(i, 0), self.menu_item(i, 1));
        let color = dye.and_then(|d| self.dye_of(&d));
        let result = banner.zip(color).map(|(banner, color)| {
            let mut out = Stack { count: 1, ..banner };
            let mut layers = match component(&out, "minecraft:banner_patterns") {
                Some(Nbt::List(l)) => l,
                _ => Vec::new(),
            };
            let layer = [("pattern", pattern.to_string()), ("color", color)];
            layers.push(Nbt::Compound(layer.into_iter().map(|(k, v)| (k.to_string(), Nbt::String(v))).collect()));
            set_component(&mut out, "minecraft:banner_patterns", Nbt::List(layers));
            out
        });
        self.set_menu_result(i, result);
    }

    // The cartography table.

    /// `CartographyTableMenu.slotsChanged` and `setupResultSlot`: a map the level has no data of
    /// leaves the result as it was.
    fn cartography_changed(&mut self, i: usize) {
        let [Some(map), Some(with)] = [0, 1].map(|n| self.menu_item(i, n)) else {
            return self.set_menu_result(i, None);
        };
        let Some(data) = self.map_data(&map) else { return };
        let extendable = self.p.data.item(&map.item).is_some_and(|it| it.has_tag("minecraft:extendable_maps"));
        let processed = |how: &str| {
            let mut st = Stack { count: 1, ..map.clone() };
            set_component(&mut st, MAP_POST_PROCESSING, Nbt::String(how.into()));
            Some(st)
        };
        let result = match with.item.as_str() {
            "minecraft:paper" if extendable && !data.locked && data.scale < 4 => processed("scale"),
            "minecraft:glass_pane" if !data.locked => processed("lock"),
            "minecraft:map" => Some(Stack { count: 2, ..map }),
            _ => None,
        };
        self.set_menu_result(i, result);
    }

    /// `Item.onCraftedBy` of a stack taken from slot `n`, if that is a result slot:
    /// only then does the level get a new map.
    pub(crate) fn map_post_process(&mut self, i: usize, n: usize, st: &mut Stack) {
        if self.menu(i).is_none_or(|m| m.kind.result_slot() != Some(n)) {
            return;
        }
        self.map_crafted(st);
    }

    /// `MapItem.onCraftedPostProcess`, which a crafter calls too.
    pub(crate) fn map_crafted(&mut self, st: &mut Stack) {
        let Some(how) = component(st, MAP_POST_PROCESSING) else { return };
        remove_component(st, MAP_POST_PROCESSING);
        if how == Nbt::String("lock".into()) {
            self.lock_map(st);
        } else {
            self.scale_map(st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::nbt::from_snbt;

    /// `BlockPos.betweenClosedStream(-2, 0, -2, 2, 1, 2)` less the inner three by three.
    #[test]
    fn a_table_looks_at_thirty_two_bookshelves() {
        assert_eq!(bookshelf_offsets().count(), 32);
    }

    /// `PatchedDataComponentMap.set` drops what the item has of itself.
    #[test]
    fn components_an_item_has_anyway_are_left_out() {
        let snbt = r#"{"minecraft:damage":0,"minecraft:repair_cost":0,"minecraft:enchantments":{}}"#;
        assert!(from_snbt(snbt).is_ok());
        let mut st = Stack { item: "minecraft:bow".into(), count: 1, max: 1, components: Some(snbt.into()) };
        tidy(&mut st);
        assert_eq!(st.components, None);
    }
}
