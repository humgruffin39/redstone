//! Furnaces, blast furnaces and smokers, as `AbstractFurnaceBlockEntity.serverTick`: fuel burnt
//! from the fuel slot while there is something to cook, the input cooked into the result slot
//! after the recipe's time, and the block lit while fuel burns.

use crate::Sim;
use crate::world::{Data, Stack};
use rdk_core::Pos;
use rdk_core::data::StateId;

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
                            let fuel = items[1].as_ref().and_then(|f| self.p.data.item(&f.item)).and_then(|i| i.cooking_fuel);
                            let (burn, speed) = fuel.unwrap_or((0, 1.0));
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
