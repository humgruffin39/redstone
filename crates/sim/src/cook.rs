//! Furnaces, blast furnaces and smokers, as `AbstractFurnaceBlockEntity.serverTick`: fuel burnt
//! from the fuel slot while there is something to cook, the input cooked into the result slot
//! after the recipe's time, and the block lit while fuel burns. Also campfires, as
//! `CampfireBlockEntity`, which cook up to four items and drop each when it is done.

use crate::vibration::{Context, GameEvent};
use crate::Sim;
use crate::world::{Data, Stack};
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::{IntArray, Nbt};

/// `CampfireBlockEntity.NUM_SLOTS`.
const CAMPFIRE_SLOTS: usize = 4;

/// A campfire's slots as its tag holds them: the items, `cookingProgress` and `cookingTime`.
struct Campfire {
    items: [Option<Stack>; CAMPFIRE_SLOTS],
    progress: [i32; CAMPFIRE_SLOTS],
    time: [i32; CAMPFIRE_SLOTS],
}

/// `AbstractFurnaceBlockEntity`'s fields beside its slots.
#[derive(Clone, Debug, Default)]
pub struct Cook {
    /// `cookingTimer`: ticks spent on the item in the input slot.
    pub spent: i32,
    /// `cookingTotalTime`.
    pub total: i32,
    /// `litTimeRemaining`.
    pub lit: i32,
    /// `litTotalTime`.
    pub lit_total: i32,
    /// `speedMultiplier`.
    pub speed: f32,
    /// `recipesUsed`: how many times each recipe has cooked since experience was last given.
    /// The game keeps them in a map by the recipe key's identity hash, whose order is not the
    /// same from one run to the next; here they stay in the order they were first used.
    pub used: Vec<(String, i32)>,
}

impl Sim {
    /// The recipe type a furnace block cooks with.
    pub(crate) fn cooking_kind(&self, s: StateId) -> &'static str {
        let info = self.p.info(s);
        if info.is_a("BlastFurnaceBlock") {
            "blasting"
        } else if info.is_a("SmokerBlock") {
            "smoking"
        } else {
            "smelting"
        }
    }

    /// `getTotalCookTime`: the recipe's time over the speed of the fuel burning.
    fn total_cook_time(time: i32, speed: f32) -> i32 {
        if speed > 0.0 { (time as f32 / speed).ceil() as i32 } else { time }
    }

    /// `AbstractFurnaceBlockEntity.setItem` on the input slot with a new item: the timer starts
    /// again, and the total is the new item's recipe time, or 200 with none.
    pub(crate) fn furnace_input_set(&mut self, pos: Pos) {
        let s = self.get(pos);
        let kind = self.cooking_kind(s);
        let Some(Data::Container(inv)) = self.bes.get(pos).map(|b| &b.data) else { return };
        let time = inv.items[0].as_ref().and_then(|i| self.p.data.cook(kind, &i.item)).map(|r| r.time);
        let speed = inv.cook.speed;
        let total = time.map_or(200, |t| Self::total_cook_time(t, speed));
        if let Some(Data::Container(inv)) = self.bes.map.get_mut(&pos).map(|e| &mut e.data) {
            inv.cook.total = total;
            inv.cook.spent = 0;
        }
    }

    /// `AbstractFurnaceBlockEntity.serverTick`.
    pub(crate) fn furnace_tick(&mut self, pos: Pos, s: StateId) {
        let Some(Data::Container(inv)) = self.bes.get(pos).map(|b| &b.data) else { return };
        if inv.items.len() != 3 {
            return;
        }
        let mut items = inv.items.clone();
        let mut c = inv.cook.clone();
        let kind = self.cooking_kind(s);
        let mut changed = false;
        let was_lit = c.lit > 0;
        if was_lit {
            c.lit -= 1;
        }
        let mut lit = c.lit > 0;
        let has_fuel = items[1].is_some();
        if lit || has_fuel && items[0].is_some() {
            if let Some(input) = items[0].clone() {
                if let Some(recipe) = self.p.data.cook(kind, &input.item).cloned() {
                    let (item, count, components) = recipe.result.clone();
                    let max = self.p.data.item(&item).map_or(64, |i| i.max_stack);
                    let result = Stack { item, count, max, components };
                    // `canBurn`: room in the result slot, up to 99 or the item's own most.
                    let fits = match &items[2] {
                        None => true,
                        Some(r) => r.same_kind(&result) && r.count + result.count <= max.min(99),
                    };
                    if result.count > 0 && fits {
                        if !lit {
                            let (burn, speed) = match items[1].clone() {
                                Some(f) => self.fuel_burn(pos, s, &f.item),
                                None => (0, 1.0),
                            };
                            c.lit = burn;
                            c.lit_total = burn;
                            c.speed = speed;
                            if c.total > 0 && c.spent < c.total {
                                let ratio = c.spent as f32 / c.total as f32;
                                c.total = Self::total_cook_time(recipe.time, c.speed);
                                c.spent = (ratio * c.total as f32).ceil() as i32;
                            }
                            if burn > 0 {
                                self.consume_fuel(pos, &mut items);
                                lit = true;
                                changed = true;
                            }
                        }
                        if lit {
                            c.spent += 1;
                            if c.spent >= c.total {
                                c.spent = 0;
                                c.total = Self::total_cook_time(recipe.time, c.speed);
                                Self::burn(&mut items, result);
                                // `setRecipeUsed`.
                                match c.used.iter_mut().find(|(id, _)| *id == recipe.id) {
                                    Some((_, n)) => *n += 1,
                                    None => c.used.push((recipe.id.clone(), 1)),
                                }
                                changed = true;
                            }
                        } else {
                            c.spent = 0;
                        }
                    } else {
                        c.spent = 0;
                    }
                }
            } else {
                c.spent = 0;
            }
        } else if c.spent > 0 {
            c.spent = (c.spent - 2).clamp(0, c.total.max(0));
        }
        if let Some(Data::Container(inv)) = self.bes.map.get_mut(&pos).map(|e| &mut e.data) {
            inv.items = items;
            inv.cook = c;
        }
        if was_lit != lit {
            changed = true;
            let lit_state = self.p.data.with(s, "lit", if lit { "true" } else { "false" });
            self.set_block(pos, lit_state, crate::level::flag::ALL);
        }
        if changed {
            self.block_entity_changed(pos);
        }
    }

    /// `AbstractFurnaceBlockEntity.getRecipesToAwardAndPopExperience` at `at`: each recipe used
    /// gives its experience times how often it cooked, the fraction left over given by chance.
    pub(crate) fn furnace_pop_experience(&mut self, pos: Pos, at: [f64; 3], used: &[(String, i32)]) {
        let p = self.p.clone();
        for (id, n) in used {
            let Some(recipe) = p.data.cooking.iter().find(|r| &r.id == id) else { continue };
            // `createExperience`: `amount * value` in float.
            let total = *n as f32 * recipe.experience;
            let mut reward = total.floor() as i32;
            let fraction = total - total.floor();
            // RANDOM: level.getRandom().nextFloat() < xpFraction, only when there is a fraction.
            if fraction != 0.0 {
                self.chance(pos, "gives a last point of experience by chance");
                if self.random.next_float() < fraction {
                    reward += 1;
                }
            }
            self.award_experience(at, reward);
        }
    }

    /// `getBurnDuration` and `getSpeedMultiplier` of fuel `item` in the furnace at `pos`
    /// (`ResolvableInt.getFromItem` over `COOKING_FUEL`, in the container's loot context): a blast
    /// furnace and a smoker burn it half as long, twice as fast, as the game data says.
    fn fuel_burn(&mut self, pos: Pos, s: StateId, item: &str) -> (i32, f32) {
        let Some(info) = self.p.data.item(item) else { return (0, 1.0) };
        let Some(c) = info.cooking_fuel_component.clone() else { return info.cooking_fuel.unwrap_or((0, 1.0)) };
        let params = crate::loot::LootParams { be: self.bes.get(pos).cloned(), ..crate::loot::LootParams::block(pos, s) };
        let mut cx = Sim::loot_context(&params, None);
        let burn = c.get("burn_time").map_or(0, |v| self.context_int(v, &mut cx));
        let speed = c.get("speed_multiplier").map_or(1.0, |v| self.context_float(v, &mut cx));
        self.loot_context_done(cx, pos, "how long the fuel burns");
        (burn, speed)
    }

    /// `consumeFuel`: one fuel used; a fuel that leaves something behind, as a lava bucket its
    /// bucket, leaves it in the slot, or drops it while more fuel remains.
    fn consume_fuel(&mut self, pos: Pos, items: &mut [Option<Stack>]) {
        let Some(fuel) = items[1].clone() else { return };
        let rem = self.p.data.item(&fuel.item).and_then(|i| i.remainder.clone());
        let left = Stack { count: fuel.count - 1, ..fuel };
        items[1] = if left.count > 0 {
            if let Some(rem) = rem {
                self.drop_remainder(pos, &rem);
            }
            Some(left)
        } else {
            rem.map(|r| self.stack_of(&r))
        };
    }

    /// `burn`: the result into its slot, a wet sponge filling a bucket in the fuel slot, and one
    /// input used.
    fn burn(items: &mut [Option<Stack>], result: Stack) {
        let input = items[0].clone().expect("an input while cooking");
        match &mut items[2] {
            None => items[2] = Some(result),
            Some(r) => r.count += result.count,
        }
        if input.item == "minecraft:wet_sponge" && items[1].as_ref().is_some_and(|f| f.item == "minecraft:bucket") {
            items[1] = Some(Stack { item: "minecraft:water_bucket".to_string(), count: 1, max: 1, components: None });
        }
        items[0] = (input.count > 1).then(|| Stack { count: input.count - 1, ..input });
    }
}

/// An item stack as `ItemStack.CODEC` saves it, with its slot when it has one.
pub(crate) fn stack_nbt(st: &Stack, slot: Option<i8>) -> Nbt {
    let mut m = std::collections::HashMap::new();
    if let Some(slot) = slot {
        m.insert("Slot".to_string(), Nbt::Byte(slot));
    }
    m.insert("id".to_string(), Nbt::String(st.item.clone()));
    m.insert("count".to_string(), Nbt::Int(st.count as i32));
    if let Some(c) = st.components.as_deref().and_then(|c| rdk_core::nbt::from_snbt(c).ok()) {
        m.insert("components".to_string(), c);
    }
    Nbt::Compound(m)
}

impl Sim {
    /// `CampfireBlockEntity.loadAdditional`.
    fn campfire(&self, pos: Pos) -> Campfire {
        let mut c = Campfire { items: Default::default(), progress: [0; CAMPFIRE_SLOTS], time: [0; CAMPFIRE_SLOTS] };
        if let Some(Nbt::List(items)) = self.be_tag(pos, "Items") {
            for it in &items {
                let Nbt::Compound(m) = it else { continue };
                let slot = match m.get("Slot") {
                    Some(Nbt::Byte(n)) => *n as usize,
                    Some(Nbt::Int(n)) => *n as usize,
                    _ => continue,
                };
                if slot < CAMPFIRE_SLOTS {
                    c.items[slot] = self.stack_from_nbt(it);
                }
            }
        }
        for (key, out) in [("CookingTimes", &mut c.progress), ("CookingTotalTimes", &mut c.time)] {
            if let Some(Nbt::IntArray(a)) = self.be_tag(pos, key) {
                for (o, v) in out.iter_mut().zip(a.iter()) {
                    *o = *v;
                }
            }
        }
        c
    }

    /// A campfire's four slots.
    pub(crate) fn campfire_items(&self, pos: Pos) -> Vec<Option<Stack>> {
        self.campfire(pos).items.to_vec()
    }

    /// `CampfireBlockEntity.saveAdditional`.
    fn set_campfire(&mut self, pos: Pos, c: &Campfire) {
        let items = c.items.iter().enumerate().filter_map(|(k, st)| st.as_ref().map(|st| stack_nbt(st, Some(k as i8))));
        self.set_be_tag(pos, "Items", Some(Nbt::List(items.collect())));
        self.set_be_tag(pos, "CookingTimes", Some(Nbt::IntArray(IntArray::new(c.progress.to_vec()))));
        self.set_be_tag(pos, "CookingTotalTimes", Some(Nbt::IntArray(IntArray::new(c.time.to_vec()))));
    }

    /// `CampfireBlockEntity.placeFood`: one of `food` goes in the first free slot, to cook as long
    /// as its recipe says. False when it has none free.
    pub(crate) fn campfire_place_food(&mut self, pos: Pos, food: &Stack) -> bool {
        let mut c = self.campfire(pos);
        let Some(slot) = c.items.iter().position(Option::is_none) else { return false };
        let Some(time) = self.p.data.cook("campfire_cooking", &food.item).map(|r| r.time) else { return false };
        c.time[slot] = time;
        c.progress[slot] = 0;
        c.items[slot] = Some(Stack { count: 1, ..food.clone() });
        self.set_campfire(pos, &c);
        true
    }

    /// The ticker `CampfireBlock.getTicker` gives on the server: cooking while lit, cooling down
    /// while not. The smoke is the client's.
    pub(crate) fn campfire_tick(&mut self, pos: Pos, s: StateId) {
        if self.p.flag(s, crate::blocks::P::Lit) {
            self.campfire_cook_tick(pos);
        } else {
            self.campfire_cooldown_tick(pos);
        }
    }

    /// `CampfireBlockEntity.cookTick`: each item cooks a tick more, and one cooked long enough is
    /// dropped as its campfire recipe's result, or as itself with none.
    fn campfire_cook_tick(&mut self, pos: Pos) {
        let mut c = self.campfire(pos);
        let mut changed = false;
        for slot in 0..CAMPFIRE_SLOTS {
            let Some(item) = c.items[slot].clone() else { continue };
            changed = true;
            c.progress[slot] += 1;
            if c.progress[slot] >= c.time[slot] {
                let result = match self.p.data.cook("campfire_cooking", &item.item) {
                    Some(r) => {
                        let (id, count, components) = r.result.clone();
                        let max = self.p.data.item(&id).map_or(64, |i| i.max_stack);
                        Stack { item: id, count, max, components }
                    }
                    None => item,
                };
                self.drop_item_stack([pos.x as f64, pos.y as f64, pos.z as f64], result);
                c.items[slot] = None;
                self.game_event_at(GameEvent::BlockChange, pos, Context::state(self.get(pos)));
            }
        }
        if changed {
            self.set_campfire(pos, &c);
            self.block_entity_changed(pos);
        }
    }

    /// `CampfireBlockEntity.cooldownTick`: an unlit campfire loses two ticks of each item's
    /// progress a tick.
    fn campfire_cooldown_tick(&mut self, pos: Pos) {
        let mut c = self.campfire(pos);
        let mut changed = false;
        for slot in 0..CAMPFIRE_SLOTS {
            if c.progress[slot] > 0 {
                changed = true;
                // `Mth.clamp`.
                let v = c.progress[slot] - 2;
                c.progress[slot] = if v < 0 { 0 } else { v.min(c.time[slot]) };
            }
        }
        if changed {
            self.set_campfire(pos, &c);
            self.block_entity_changed(pos);
        }
    }
}
