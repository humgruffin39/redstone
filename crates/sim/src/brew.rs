//! Brewing stands, as `BrewingStandBlockEntity.serverTick`: fuel taken from the fuel slot, a brew
//! of 400 ticks while the ingredient and some bottle make a recipe, the bottles turned at its end,
//! and the block showing which bottle slots are full.

use crate::Sim;
use crate::level::flag;
use crate::world::{Data, Stack};
use rdk_core::Pos;
use rdk_core::data::StateId;

impl Sim {
    fn brew_items(&self, pos: Pos) -> Option<Vec<Option<Stack>>> {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Container(i)) if i.items.len() == 5 => Some(i.items.clone()),
            _ => None,
        }
    }

    /// `isBrewable`: an ingredient, and some bottle a recipe turns with it.
    fn brewable(&self, items: &[Option<Stack>]) -> bool {
        let Some(ing) = &items[3] else { return false };
        if !self.p.data.brewing_reagent(&ing.item) {
            return false;
        }
        items[..3].iter().flatten().any(|b| {
            self.p.data.brew((&b.item, b.components.as_deref()), (&ing.item, ing.components.as_deref())).is_some()
        })
    }

    /// `BrewingStandBlockEntity.serverTick`.
    pub(crate) fn brewing_tick(&mut self, pos: Pos, s: StateId) {
        let Some(mut items) = self.brew_items(pos) else { return };
        let Some(Data::Container(inv)) = self.bes.get(pos).map(|b| &b.data) else { return };
        let mut b = inv.brew.clone();
        let mut changed = false;
        if b.fuel <= 0
            && let Some(fuel) = items[4].clone()
            && let Some((uses, speed)) = self.p.data.item(&fuel.item).and_then(|i| i.brewing_fuel)
        {
            b.fuel = uses;
            b.total_fuel = uses;
            b.speed = speed;
            let rem = self.p.data.item(&fuel.item).and_then(|i| i.remainder.clone());
            let left = Stack { count: fuel.count - 1, ..fuel };
            items[4] = if left.count > 0 {
                if let Some(rem) = rem {
                    self.drop_remainder(pos, &rem);
                }
                Some(left)
            } else {
                rem.map(|r| self.stack_of(&r))
            };
            changed = true;
        }
        let brewable = self.brewable(&items);
        if b.time > 0 {
            b.time -= 1;
            let ingredient = items[3].as_ref().map(|i| i.item.clone());
            if b.time == 0 && brewable {
                self.do_brew(pos, &mut items);
            } else if !brewable || ingredient != b.ingredient {
                b.time = 0;
            }
            changed = true;
        } else if brewable && b.fuel > 0 {
            let speed = if b.speed > 0.0 { b.speed } else { 1.0 };
            b.fuel -= 1;
            b.time = (400.0f32 / speed).ceil() as i32;
            b.total_time = b.time;
            b.ingredient = items[3].as_ref().map(|i| i.item.clone());
            changed = true;
        }
        let bits = [items[0].is_some(), items[1].is_some(), items[2].is_some()];
        let show = b.shown != Some(bits);
        b.shown = Some(bits);
        if let Some(Data::Container(inv)) = self.bes.map.get_mut(&pos).map(|e| &mut e.data) {
            inv.items = items;
            inv.brew = b;
        }
        if changed {
            self.block_entity_changed(pos);
        }
        if show && self.p.info(s).is_a("BrewingStandBlock") {
            let mut st = s;
            for (i, full) in bits.iter().enumerate() {
                st = self.p.data.with(st, &format!("has_bottle_{i}"), if *full { "true" } else { "false" });
            }
            self.set_block(pos, st, flag::CLIENTS);
        }
    }

    /// `doBrew`: every bottle a recipe turns is turned, and one ingredient used.
    fn do_brew(&mut self, pos: Pos, items: &mut [Option<Stack>]) {
        let ing = items[3].clone().expect("an ingredient while brewing");
        for slot in items.iter_mut().take(3) {
            let Some(bottle) = slot else { continue };
            let out = self
                .p
                .data
                .brew((&bottle.item, bottle.components.as_deref()), (&ing.item, ing.components.as_deref()))
                .map(|r| r.output.clone());
            if let Some((item, components)) = out {
                let max = self.p.data.item(&item).map_or(64, |i| i.max_stack);
                *slot = Some(Stack { item, count: 1, max, components });
            }
        }
        let rem = self.p.data.item(&ing.item).and_then(|i| i.remainder.clone());
        let left = Stack { count: ing.count - 1, ..ing };
        items[3] = if left.count > 0 {
            if let Some(rem) = rem {
                self.drop_remainder(pos, &rem);
            }
            Some(left)
        } else {
            rem.map(|r| self.stack_of(&r))
        };
    }

    pub(crate) fn stack_of(&self, item: &str) -> Stack {
        let max = self.p.data.item(item).map_or(64, |i| i.max_stack);
        Stack { item: item.to_string(), count: 1, max, components: None }
    }

    /// `Containers.dropItemStack` of what an ingredient or fuel leaves behind while more remains.
    pub(crate) fn drop_remainder(&mut self, pos: Pos, item: &str) {
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.4, pos.z as f64 + 0.5];
        let st = self.stack_of(item);
        self.spawn_item(at, st, 10);
        self.note(pos, "drops what an ingredient leaves behind; where it lands is not the game's");
    }
}
