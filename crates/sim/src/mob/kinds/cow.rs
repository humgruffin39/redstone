use crate::Sim;
use crate::living::Slot;
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;
use std::any::Any;

#[derive(Debug)]
pub struct Cow;

#[derive(Clone, Debug)]
pub struct CowExt {
    /// `minecraft:temperate`, `minecraft:warm` or `minecraft:cold`.
    pub variant: &'static str,
    /// One of [`COW_SOUND_VARIANTS`].
    pub sound_variant: &'static str,
}

impl MobExt for CowExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The `cow_sound_variant` registry in id order.
pub(crate) const COW_SOUND_VARIANTS: [&str; 2] = ["minecraft:classic", "minecraft:moody"];

fn cow_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:cow_food")
}

pub(crate) fn cow_mob_interact(sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
    let bucket = sim.living(player).item(hand).is_some_and(|s| s.item == "minecraft:bucket");
    if bucket && !sim.living(i).is_baby() {
        let milk = sim.stack_of("minecraft:milk_bucket");
        sim.player_filled_result(player, hand, milk, true);
        return true;
    }
    sim.animal_mob_interact(i, player, hand)
}

impl MobKind for Cow {
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        cow_mob_interact(sim, i, player, hand)
    }

    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, float);
        g.add(1, PanicGoal::new(2.0));
        g.add(2, BreedGoal::new(1.0));
        g.add(3, TemptGoal::new(1.25, cow_food, false));
        g.add(4, FollowParentGoal::new(1.25));
        g.add(5, RandomStrollGoal::water_avoiding(1.0));
        g.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(7, RandomLookAroundGoal::new());
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CowExt { variant: "minecraft:temperate", sound_variant: "minecraft:classic" }))
    }

    /// RANDOM: both variants come from the level's generator.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        let v = sim.spawn_variant("minecraft:cow_variant", p);
        let s = COW_SOUND_VARIANTS[sim.random.next_int(2) as usize];
        if let Some(e) = sim.mob_ext_mut::<CowExt>(i) {
            e.variant = v.unwrap_or(e.variant);
            e.sound_variant = s;
        }
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        cow_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.45, 0.7, 0.69))
    }

    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:cow", at, &opts)?;
        let from = if sim.entities[i].random.next_bool() { i } else { partner };
        let v = sim.mob_ext::<CowExt>(from).map(|e| e.variant);
        let c = sim.index_of(uid)?;
        if let (Some(e), Some(v)) = (sim.mob_ext_mut::<CowExt>(c), v) {
            e.variant = v;
        }
        Some(c)
    }
}
