//! `Pig`: a goal-driven animal that wanders, panics, follows carrots (and a carrot on a stick),
//! breeds and follows its parents. It takes a saddle, is boosted by a carrot on a stick
//! (`ItemBasedSteering`), and lightning turns it into a zombified piglin.

use crate::Sim;
use crate::living::Slot;
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;
use std::any::Any;

/// `minecraft:pig`.
#[derive(Debug)]
pub struct Pig;

/// What a `Pig` keeps: its variant and its `ItemBasedSteering` (`boosting`, `boostTime` and
/// `DATA_BOOST_TIME`, the boost's length).
#[derive(Clone, Debug)]
pub struct PigExt {
    /// `minecraft:temperate`, `minecraft:warm` or `minecraft:cold`.
    pub variant: &'static str,
    /// One of [`PIG_SOUND_VARIANTS`].
    pub sound_variant: &'static str,
    pub boosting: bool,
    pub boost_time: i32,
    pub boost_time_total: i32,
}

impl MobExt for PigExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The `pig_sound_variant` registry in id order.
pub(crate) const PIG_SOUND_VARIANTS: [&str; 3] = ["minecraft:big", "minecraft:classic", "minecraft:mini"];

fn ext(sim: &Sim, i: usize) -> &PigExt {
    sim.mob_ext::<PigExt>(i).expect("a pig")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut PigExt {
    sim.mob_ext_mut::<PigExt>(i).expect("a pig")
}

/// `i -> i.is(Items.CARROT_ON_A_STICK)`.
fn carrot_on_a_stick(_sim: &Sim, s: &Stack) -> bool {
    s.item == "minecraft:carrot_on_a_stick"
}

/// `i -> i.is(ItemTags.PIG_FOOD)`.
fn pig_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:pig_food")
}

impl MobKind for Pig {
    /// `Pig.canUseSlot`: the saddle only alive and grown.
    fn can_use_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot != Slot::Saddle || sim.is_alive(i) && !sim.living(i).is_baby()
    }

    /// `Pig.canDispenserEquipIntoSlot`: the saddle, else as `Mob`.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot == Slot::Saddle || self.can_pick_up_loot(sim, i)
    }

    /// `playEatingSound`: `makeSound` of its sound set's eating sound.
    fn play_eating_sound(&self, sim: &mut Sim, i: usize) {
        sim.voice_pitch(i);
    }

    /// `Pig.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, float);
        g.add(1, PanicGoal::new(1.25));
        g.add(3, BreedGoal::new(1.0));
        g.add(4, TemptGoal::new(1.2, carrot_on_a_stick, false));
        g.add(4, TemptGoal::new(1.2, pig_food, false));
        g.add(5, FollowParentGoal::new(1.1));
        g.add(6, RandomStrollGoal::water_avoiding(1.0));
        g.add(7, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(8, RandomLookAroundGoal::new());
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(PigExt {
            variant: "minecraft:temperate",
            sound_variant: "minecraft:classic",
            boosting: false,
            boost_time: 0,
            boost_time_total: 0,
        }))
    }

    /// `Pig.finalizeSpawn`: the variant for the biome and a sound variant, both from the level's
    /// generator, then `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        if let Some(v) = sim.spawn_variant("minecraft:pig_variant", p) {
            ext_mut(sim, i).variant = v;
        }
        // RANDOM: `PigSoundVariants.pickRandomSoundVariant`: `registry.getRandom(random)` over
        // `big`, `classic` and `mini`: `random.nextInt(3)`.
        ext_mut(sim, i).sound_variant = PIG_SOUND_VARIANTS[sim.random.next_int(3) as usize];
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        pig_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.45, 0.45, 0.40625))
    }

    /// `Pig.thunderHit`: off peaceful, `convertTo(ZOMBIFIED_PIGLIN, single(this, false, true))`,
    /// whose callback gives the piglin a golden weapon drawn from the pig's generator and makes
    /// it persistent; on peaceful, `Entity.thunderHit`.
    fn thunder_hit(&self, sim: &mut Sim, i: usize, _bolt: u64) -> bool {
        if sim.difficulty_id() == 0 {
            return false;
        }
        let Some(j) = sim.mob_convert_to(i, "minecraft:zombified_piglin", false, true) else { return false };
        // `zp.populateDefaultEquipmentSlots(this.getRandom(), ...)`.
        // RANDOM: `random.nextInt(20) == 0 ? Items.GOLDEN_SPEAR : Items.GOLDEN_SWORD`, on the pig's
        // generator.
        let spear = sim.entities[i].random.next_int(20) == 0;
        let item = if spear { "minecraft:golden_spear" } else { "minecraft:golden_sword" };
        let st = sim.stack_of(item);
        sim.living_mut(j).equipment[Slot::MainHand as usize] = Some(st);
        sim.mob_mut(j).persistent = true;
        let uid = sim.entities[j].uid;
        let me = sim.entities[i].uid;
        sim.mob_finish_conversion(me, uid);
        true
    }

    /// `get(DataComponents.PIG_VARIANT)`.
    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "minecraft:components": { "minecraft:pig/variant": ext(sim, i).variant } }))
    }

    /// `Pig.getBreedOffspring`: a new pig, then a draw for whose variant it takes.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:pig", at, &opts)?;
        let c = sim.index_of(uid)?;
        // RANDOM: `this.random.nextBoolean() ? this.getVariant() : partnerPig.getVariant()`.
        let mine = sim.entities[i].random.next_bool();
        let v = if mine { ext(sim, i).variant } else { ext(sim, partner).variant };
        ext_mut(sim, c).variant = v;
        Some(c)
    }

    /// `Pig.getControllingPassenger`: a player on the saddle holding a carrot on a stick in either hand.
    fn controlling_player(&self, sim: &Sim, i: usize) -> Option<usize> {
        let p = sim.entities[i].passengers.first().and_then(|&u| sim.index_of(u))?;
        if !sim.is_player(p) || !sim.has_valid_equippable_item_for_slot(i, Slot::Saddle) {
            return None;
        }
        let holds = [Slot::MainHand, Slot::OffHand]
            .iter()
            .any(|&hand| sim.living(p).item(hand).is_some_and(|s| carrot_on_a_stick(sim, s)));
        holds.then_some(p)
    }

    /// `Pig.tickRidden` turns the pig and ticks its boost. In `LivingEntity.travelRidden` the
    /// rider's client moves it, so the server zeroes the velocity.
    fn travel_ridden(&self, sim: &mut Sim, i: usize, player: usize) {
        let (y, x) = (sim.living(player).y_rot, sim.living(player).x_rot * 0.5);
        let l = sim.living_mut(i);
        l.y_rot = y % 360.0;
        l.x_rot = x % 360.0;
        l.y_rot_o = l.y_rot;
        l.y_body_rot = l.y_rot;
        l.y_head_rot = l.y_rot;
        // `ItemBasedSteering.tickBoost` compares the old time, then increments it.
        let e = ext_mut(sim, i);
        if e.boosting {
            let t = e.boost_time;
            e.boost_time += 1;
            if t > e.boost_time_total {
                e.boosting = false;
                e.boost_time_total = 0;
            }
        }
        sim.entities[i].vel = [0.0; 3];
        let p = sim.entities[i].block_pos();
        sim.note(p, "a player steers a saddled pig with a carrot on a stick, which the simulator does not copy");
    }
}

impl Sim {
    /// A player puts a saddle on pig `uid` (`Equippable.equipOnTarget`): only a living adult
    /// pig with no saddle takes it, as a guaranteed drop. Returns whether it did.
    pub fn saddle_pig(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<PigExt>(i).is_none() {
            return false;
        }
        // `isEquippableInSlot` (`canUseSlot(SADDLE)`: alive and not a baby), `!hasItemInSlot`,
        // `isAlive`.
        if !self.is_alive(i) || self.living(i).is_baby() || self.living(i).item(Slot::Saddle).is_some() {
            return false;
        }
        let st = self.stack_of("minecraft:saddle");
        self.living_mut(i).equipment[Slot::Saddle as usize] = Some(st);
        self.mob_mut(i).drop_chances[Slot::Saddle as usize] = 2.0;
        true
    }

    /// `Pig.boost`, as a player's carrot on a stick does (`ItemSteerable.boost`): unless already
    /// boosting, a boost whose length is drawn. Returns whether it started one.
    pub fn pig_boost(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<PigExt>(i).is_none_or(|e| e.boosting) {
            return false;
        }
        // RANDOM: `ItemBasedSteering.boost`: `random.nextIntBetweenInclusive(140, 700)`, on the
        // pig's generator.
        let total = self.entities[i].random.next_int_between(140, 700);
        let e = ext_mut(self, i);
        e.boosting = true;
        e.boost_time = 0;
        e.boost_time_total = total;
        true
    }

    /// A pig's steering: whether it is boosting and the boost's length (`DATA_BOOST_TIME`).
    pub fn pig_boost_state(&self, uid: u64) -> Option<(bool, i32)> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        let e = self.mob_ext::<PigExt>(i)?;
        Some((e.boosting, e.boost_time_total))
    }
}
