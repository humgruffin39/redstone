//! `Cow` (and what it takes from `AbstractCow`): a goal-driven animal that wanders, panics when
//! hurt, follows wheat, breeds and follows its parents.

use crate::Sim;
use crate::living::Slot;
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;
use std::any::Any;

/// `minecraft:cow`.
#[derive(Debug)]
pub struct Cow;

/// What a `Cow` keeps: how it looks and sounds.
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

/// `i -> i.is(ItemTags.COW_FOOD)`.
fn cow_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:cow_food")
}

/// `AbstractCow.mobInteract`: a bucket on an adult becomes a milk bucket; otherwise `Animal`'s.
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

    /// `AbstractCow.registerGoals`.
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

    /// `Cow.finalizeSpawn`: the variant for the biome and a sound variant, both from the level's
    /// generator, then `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        let v = sim.spawn_variant("minecraft:cow_variant", p);
        // RANDOM: `CowSoundVariants.pickRandomSoundVariant`: `registry.getRandom(random)` over
        // `classic` and `moody`: `random.nextInt(2)`.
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

    /// `AbstractCow` takes the cow's dimensions halved; `Cow` its own.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.45, 0.7, 0.69))
    }

    /// `Cow.getBreedOffspring`: a new cow, then a draw for whose variant it takes.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:cow", at, &opts)?;
        // RANDOM: `this.random.nextBoolean() ? this.getVariant() : partnerCow.getVariant()`.
        let from = if sim.entities[i].random.next_bool() { i } else { partner };
        let v = sim.mob_ext::<CowExt>(from).map(|e| e.variant);
        let c = sim.index_of(uid)?;
        if let (Some(e), Some(v)) = (sim.mob_ext_mut::<CowExt>(c), v) {
            e.variant = v;
        }
        Some(c)
    }
}
