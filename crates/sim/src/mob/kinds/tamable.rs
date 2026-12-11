//! What `TamableAnimal` adds that more than one tame type shares: taming, feeding, the panic
//! goal that teleports to the owner, and `canAttack`. The goals of tame animals are in
//! `goals/tame.rs`.

use crate::Sim;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::PanicGoal;
use crate::world::Stack;

/// `FoodProperties.nutrition` of the foods tame animals eat (`Foods`), by item id.
pub(crate) fn food_nutrition(item: &str) -> Option<i32> {
    Some(match item.trim_start_matches("minecraft:") {
        "apple" | "chorus_fruit" | "enchanted_golden_apple" | "golden_apple" | "rotten_flesh" => 4,
        "baked_potato" | "bread" | "cooked_cod" | "cooked_rabbit" => 5,
        "beef" | "carrot" | "porkchop" | "rabbit" => 3,
        "beetroot" | "dried_kelp" | "potato" | "pufferfish" | "tropical_fish" => 1,
        "beetroot_soup" | "mushroom_stew" | "suspicious_stew" | "cooked_chicken" | "cooked_mutton"
        | "cooked_salmon" | "golden_carrot" | "honey_bottle" => 6,
        "chicken" | "cod" | "cookie" | "melon_slice" | "mutton" | "poisonous_potato" | "salmon" | "spider_eye"
        | "sweet_berries" | "glow_berries" => 2,
        "cooked_beef" | "cooked_porkchop" | "pumpkin_pie" => 8,
        "rabbit_stew" => 10,
        _ => return None,
    })
}

impl Sim {
    /// `TamableAnimal.tame(player)`: tame (`setTame(true, true)`, whose side effects the
    /// caller applies) and owned by the player.
    pub(crate) fn tamable_tame(&mut self, i: usize, player: usize) {
        let uid = self.entities[player].uid;
        self.mob_mut(i).owner = Some(uid);
    }

    /// `TamableAnimal.isOwnedBy(entity)`.
    pub fn tamable_is_owned_by(&self, i: usize, j: usize) -> bool {
        self.mob(i).owner == Some(self.entities[j].uid)
    }

    /// `TamableAnimal.setOrderedToSit`.
    pub fn tamable_set_ordered_to_sit(&mut self, i: usize, sit: bool) {
        self.mob_mut(i).ordered_to_sit = sit;
    }

    /// `TamableAnimal.feed(player, hand, stack, healingFactor, defaultHeal)`: the item is used up
    /// and the animal heals by the food's nutrition times the factor (or the default).
    pub(crate) fn tamable_feed(&mut self, i: usize, player: usize, hand: Slot, st: &Stack, factor: f32, default: f32) {
        self.use_player_item(player, hand);
        let heal = food_nutrition(&st.item).map_or(default, |n| factor * n as f32);
        self.living_heal(i, heal);
    }

    /// `TamableAnimal.canAttack`: never its owner.
    pub(crate) fn tamable_can_attack(&self, i: usize, target: usize) -> bool {
        !self.tamable_is_owned_by(i, target)
    }

    /// `TamableAnimal.spawnTamingParticles`, run on the server by the types that call it there
    /// (an ocelot learning to trust): seven particles, each drawing three speeds and a place.
    pub(crate) fn tamable_taming_particles(&mut self, i: usize) {
        for _ in 0..7 {
            let r = &mut self.entities[i].random;
            // RANDOM: `this.random.nextGaussian() * 0.02` three times, then `getRandomX(1.0)`,
            // `getRandomY()`, `getRandomZ(1.0)`.
            r.next_gaussian();
            r.next_gaussian();
            r.next_gaussian();
            self.random_xyz(i, 1.0);
        }
    }
}

/// `TamableAnimal.TamableAnimalPanicGoal`: a [`PanicGoal`] that first teleports to an owner
/// 12 blocks away or more, when the animal may move to it.
#[derive(Clone, Debug)]
pub struct TamableAnimalPanicGoal {
    pub base: PanicGoal,
}

impl TamableAnimalPanicGoal {
    /// `new TamableAnimalPanicGoal(speedModifier, panicCausingDamageTypes)`.
    pub fn new(speed_modifier: f64, causes: &'static str) -> TamableAnimalPanicGoal {
        TamableAnimalPanicGoal { base: PanicGoal::with_causes(speed_modifier, causes) }
    }
}

impl Goal for TamableAnimalPanicGoal {
    goal_basics!("TamableAnimalPanicGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn is_panic(&self) -> bool {
        true
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if !sim.tamable_unable_to_move_to_owner(me) && sim.tamable_should_try_teleport_to_owner(me) {
            sim.tamable_try_to_teleport_to_owner(me);
        }
        self.base.tick(sim, me);
    }
}
