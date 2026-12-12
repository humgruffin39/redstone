//! `Cow` (and what it takes from `AbstractCow`): a goal-driven animal that wanders, panics when
//! hurt, follows wheat, breeds and follows its parents.

use crate::Sim;
use crate::living::Slot;
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;

/// `minecraft:cow`.
#[derive(Debug)]
pub struct Cow;

/// `i -> i.is(ItemTags.COW_FOOD)`.
fn cow_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:cow_food")
}

/// `AbstractCow.mobInteract`: a bucket on an adult becomes a milk bucket; otherwise `Animal`'s.
pub(crate) fn cow_mob_interact(sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
    let bucket = sim.living(player).item(hand).is_some_and(|s| s.item == "minecraft:bucket");
    if bucket && !sim.living(i).is_baby() {
        let milk = sim.stack_of("minecraft:milk_bucket");
        sim.player_fill_held(player, hand, milk);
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

    /// `Cow.finalizeSpawn`: the variant for the biome and a sound variant, both from the level's
    /// generator, then `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // RANDOM: `VariantUtils.selectVariantToSpawn` picks among the variants of the highest
        // priority that fit with `Util.getRandomSafe`: `random.nextInt(1)`. The simulator has
        // no biomes: only `temperate`, the default, fits.
        sim.random.next_int(1);
        // RANDOM: `CowSoundVariants.pickRandomSoundVariant`: `registry.getRandom(random)` over
        // `classic` and `moody`: `random.nextInt(2)`.
        sim.random.next_int(2);
        let p = sim.entities[i].block_pos();
        sim.note(p, "a cow's variant depends on the biome, which the simulator takes to be temperate");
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
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:cow", at, &opts)?;
        // RANDOM: `this.random.nextBoolean() ? this.getVariant() : partnerCow.getVariant()`.
        sim.entities[i].random.next_bool();
        sim.index_of(uid)
    }
}
