use crate::Sim;
use crate::living::Slot;
use crate::vibration::GameEvent;
use crate::world::Stack;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};

#[derive(Clone, Debug)]
pub struct UsingItem {
    /// Only [`Slot::MainHand`] or [`Slot::OffHand`].
    pub hand: Slot,
    pub item: Stack,
    /// Ticks left.
    pub remaining: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    None,
    Hold,
    Timed(i32),
    Crossbow,
    Consumable { ticks: i32, drink: bool },
}

fn use_of(item: &str) -> Use {
    match item.trim_start_matches("minecraft:") {
        "bow" | "trident" | "shield" => Use::Hold,
        "crossbow" => Use::Crossbow,
        "brush" => Use::Timed(200),
        id if id == "bundle" || id.ends_with("_bundle") => Use::Timed(200),
        "spyglass" => Use::Timed(1200),
        "goat_horn" => Use::Timed(140),
        "potion" | "milk_bucket" | "ominous_bottle" => Use::Consumable { ticks: 32, drink: true },
        "honey_bottle" => Use::Consumable { ticks: 40, drink: true },
        "dried_kelp" => Use::Consumable { ticks: 16, drink: false },
        _ if super::melee::is_spear(item) => Use::Hold,
        _ => Use::None,
    }
}

/// Foods of `Consumables.defaultFood()`; the others are in [`use_of`].
const FOODS: &[&str] = &[
    "beetroot",
    "beetroot_soup",
    "chorus_fruit",
    "cod",
    "enchanted_golden_apple",
    "mushroom_stew",
    "poisonous_potato",
    "pufferfish",
    "rabbit_stew",
    "rotten_flesh",
    "salmon",
    "spider_eye",
    "suspicious_stew",
    "tropical_fish",
    "apple",
    "baked_potato",
    "beef",
    "bread",
    "carrot",
    "chicken",
    "cooked_beef",
    "cooked_chicken",
    "cooked_cod",
    "cooked_mutton",
    "cooked_porkchop",
    "cooked_rabbit",
    "cooked_salmon",
    "cookie",
    "golden_apple",
    "golden_carrot",
    "melon_slice",
    "mutton",
    "porkchop",
    "potato",
    "pumpkin_pie",
    "rabbit",
    "sweet_berries",
    "glow_berries",
];

fn use_of_stack(stack: &Stack) -> Use {
    match use_of(&stack.item) {
        Use::None if FOODS.contains(&stack.item.trim_start_matches("minecraft:")) => {
            Use::Consumable { ticks: 32, drink: false }
        }
        u => u,
    }
}

pub(crate) fn consumable(stack: &Stack) -> bool {
    matches!(use_of_stack(stack), Use::Consumable { .. })
}

pub(crate) fn needs_hunger(stack: &Stack) -> bool {
    let id = stack.item.trim_start_matches("minecraft:");
    matches!(use_of_stack(stack), Use::Consumable { drink: false, .. })
        && !matches!(id, "golden_apple" | "enchanted_golden_apple" | "chorus_fruit" | "suspicious_stew")
}

pub fn use_duration(stack: &Stack) -> i32 {
    match use_of_stack(stack) {
        Use::None => 0,
        Use::Hold | Use::Crossbow => 72000,
        Use::Consumable { ticks, .. } | Use::Timed(ticks) => ticks,
    }
}

pub fn crossbow_charged(stack: &Stack) -> bool {
    match stack.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => {
            matches!(m.get("minecraft:charged_projectiles"), Some(Nbt::List(l)) if !l.is_empty())
        }
        _ => false,
    }
}

/// Charges with an arrow, which is what `Monster.getProjectile` gives.
pub fn set_crossbow_charged(stack: &mut Stack, charged: bool) {
    let mut comps = match stack.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => Default::default(),
    };
    if charged {
        let mut arrow = std::collections::HashMap::new();
        arrow.insert("id".to_string(), Nbt::String("minecraft:arrow".into()));
        comps.insert("minecraft:charged_projectiles".to_string(), Nbt::List(vec![Nbt::Compound(arrow)]));
    } else {
        comps.remove("minecraft:charged_projectiles");
    }
    stack.components = if comps.is_empty() { None } else { Some(to_snbt(&Nbt::Compound(comps))) };
}

pub fn crossbow_charge_duration(sim: &mut Sim, i: usize, stack: Option<&Stack>) -> i32 {
    let secs = match stack {
        Some(st) => sim.ench_unfiltered(st, "minecraft:crossbow_charge_time", i, 1.25).max(0.0),
        None => 1.25,
    };
    (secs * 20.0).floor() as i32
}

impl Sim {
    pub fn mob_is_using_item(&self, i: usize) -> bool {
        self.living(i).using.is_some()
    }

    pub fn mob_is_holding(&self, i: usize, item: &str) -> bool {
        let l = self.living(i);
        [Slot::MainHand, Slot::OffHand].iter().any(|s| l.item(*s).is_some_and(|st| st.item == item))
    }

    pub fn mob_weapon_hand(&self, i: usize, item: &str) -> Slot {
        if self.living(i).item(Slot::MainHand).is_some_and(|s| s.item == item) { Slot::MainHand } else { Slot::OffHand }
    }

    pub fn mob_start_using_item(&mut self, i: usize, hand: Slot) {
        let Some(stack) = self.living(i).item(hand).cloned() else { return };
        if self.mob_is_using_item(i) {
            return;
        }
        if use_of_stack(&stack) == Use::None {
            let p = self.entities[i].block_pos();
            self.note(p, format!("using {} is not copied", stack.item));
        }
        let remaining = use_duration(&stack);
        if self.is_kinetic_weapon(&stack) {
            self.living_mut(i).recent_kinetic = Some(Vec::new());
        }
        let heard = self.use_vibrates(&stack);
        self.living_mut(i).using = Some(UsingItem { hand, item: stack, remaining });
        if heard {
            self.entity_event(i, GameEvent::ItemInteractStart, None);
        }
    }

    /// `ItemStack.causeUseVibration`.
    fn use_vibrates(&self, st: &Stack) -> bool {
        match self.item_component(st, "minecraft:use_effects") {
            Some(c) => c.get("interact_vibrations").and_then(serde_json::Value::as_bool).unwrap_or(true),
            None => !super::melee::is_spear(&st.item),
        }
    }

    pub fn mob_ticks_using_item(&self, i: usize) -> i32 {
        self.living(i).using.as_ref().map_or(0, |u| use_duration(&u.item) - u.remaining)
    }

    pub fn mob_use_item(&self, i: usize) -> Option<&Stack> {
        self.living(i).using.as_ref().map(|u| &u.item)
    }

    pub(crate) fn mob_updating_using_item(&mut self, i: usize) {
        let Some(u) = self.living(i).using.clone() else { return };
        match self.living(i).item(u.hand).cloned() {
            Some(held) if held.item == u.item.item => {
                self.living_mut(i).using.as_mut().expect("in use").item = held;
                self.mob_update_using_item(i);
            }
            _ => self.mob_stop_using_item(i),
        }
    }

    fn mob_update_using_item(&mut self, i: usize) {
        let u = self.living(i).using.clone().expect("in use");
        self.mob_on_use_tick(i, &u);
        let Some(u) = self.living_mut(i).using.as_mut() else { return };
        u.remaining -= 1;
        let crossbow = use_of_stack(&u.item) == Use::Crossbow;
        if u.remaining == 0 && !crossbow {
            self.mob_complete_using_item(i);
        }
    }

    fn mob_on_use_tick(&mut self, i: usize, u: &UsingItem) {
        if self.is_kinetic_weapon(&u.item) {
            self.kinetic_damage_entities(i, &u.item, u.remaining, u.hand);
            return;
        }
        if u.item.item == "minecraft:brush" && self.is_player(i) {
            self.brush_tick(i, u.remaining);
            return;
        }
        if u.item.item.ends_with("bundle") && self.is_player(i) {
            // `BundleItem.onUseTick`: one stack at once, then one every other tick from the 11th.
            if u.remaining == 200 || u.remaining < 190 && u.remaining % 2 == 0 {
                self.drop_from_bundle(i, u.hand);
            }
            return;
        }
        match use_of_stack(&u.item) {
            Use::Consumable { ticks, drink } => {
                // `Consumable.shouldEmitParticlesAndSounds`.
                let used = ticks - u.remaining;
                let wait = (ticks as f32 * 0.21875) as i32;
                if used > wait && u.remaining % 4 == 0 {
                    self.consume_sounds(i, drink, 5);
                }
            }
            Use::Crossbow => {
                // `CrossbowItem.onUseTick`: the charging sounds draw no random number.
                let charge = crossbow_charge_duration(self, i, Some(&u.item));
                let percent = (use_duration(&u.item) - u.remaining) as f32 / charge as f32;
                let mut st = u.item.clone();
                if percent >= 1.0 && !crossbow_charged(&u.item) && self.crossbow_load(i, &mut st) {
                    let hand = u.hand;
                    self.living_mut(i).equipment[hand as usize] = Some(st.clone());
                    self.living_mut(i).using.as_mut().expect("in use").item = st;
                    // The pitch of the loading end sound.
                    self.random.next_float();
                }
            }
            Use::Hold | Use::Timed(_) | Use::None => {}
        }
    }

    fn mob_complete_using_item(&mut self, i: usize) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if kind.finish_using_item(self, i) {
                self.mob_stop_using_item(i);
                return;
            }
        }
        if let Some(u) = self.living(i).using.clone().filter(|_| self.is_player(i)) {
            if consumable(&u.item) {
                self.player_finish_consuming(i, u.hand);
            }
            self.mob_stop_using_item(i);
            return;
        }
        let p = self.entities[i].block_pos();
        let item = self.living(i).using.as_ref().map(|u| u.item.item.clone()).unwrap_or_default();
        self.note(p, format!("what finishing using {item} does is not copied"));
        self.mob_stop_using_item(i);
    }

    pub fn mob_release_using_item(&mut self, i: usize) {
        if let Some(u) = self.living(i).using.clone()
            && let Some(held) = self.living(i).item(u.hand).cloned().filter(|h| h.item == u.item.item)
        {
            if self.is_player(i) {
                self.player_release_using(i, u.hand, &held, use_duration(&held) - u.remaining);
            }
        }
        if let Some(u) = self.living(i).using.clone()
            && self.living(i).item(u.hand).is_some_and(|h| h.item == u.item.item)
            && use_of_stack(&u.item) == Use::Crossbow
        {
            // `CrossbowItem.useOnRelease`: the use is updated once more.
            self.mob_updating_using_item(i);
        }
        self.mob_stop_using_item(i);
    }

    pub fn mob_stop_using_item(&mut self, i: usize) {
        let was = self.living_mut(i).using.take();
        self.living_mut(i).recent_kinetic = None;
        if was.is_some_and(|u| self.use_vibrates(&u.item)) {
            self.entity_event(i, GameEvent::ItemInteractFinish, None);
        }
    }
}
