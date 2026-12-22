//! `Spider` and `CaveSpider`: monsters that climb walls they bump into, leap at their target,
//! give up the hunt in the light, cannot be poisoned and walk through cobwebs; a cave spider's
//! bite poisons.

use crate::Sim;
use crate::living::EffectInstance;
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, FloatGoal, HurtByTargetGoal, LeapAtTargetGoal, LookAtPlayerGoal, MeleeAttackGoal,
    NearestAttackableTargetGoal, RandomLookAroundGoal, RandomStrollGoal, no_creative_or_spectator,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::path::NavKind;
use std::any::Any;

/// `minecraft:spider`.
#[derive(Debug)]
pub struct Spider;

/// `minecraft:cave_spider`.
#[derive(Debug)]
pub struct CaveSpider;

/// A spider's `DATA_FLAGS_ID`: whether it climbs.
#[derive(Clone, Debug)]
pub struct SpiderExt {
    pub climbing: bool,
}

impl MobExt for SpiderExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    /// `Spider.isClimbing` of the spider with id `uid`.
    pub fn spider_climbing(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<SpiderExt>(i).map(|s| s.climbing)
    }

    /// `Spider.finalizeSpawn` after `Mob`'s: one in a hundred brings a skeleton rider, and on
    /// hard a few get a lasting effect.
    fn spider_finalize_spawn(&mut self, i: usize, reason: SpawnReason) {
        self.mob_finalize_spawn(i, reason);
        // RANDOM: `random.nextInt(100) == 0` on `level.getRandom()`.
        if self.random.next_int(100) == 0 {
            let (at, y_rot) = (self.entities[i].pos, self.living(i).y_rot);
            let mut opts = MobOptions { reason: Some(reason), ..MobOptions::default() };
            opts.living.y_rot = Some(y_rot);
            if let Some(uid) = self.summon_mob("minecraft:skeleton", at, &opts) {
                let me = self.entities[i].uid;
                self.start_riding(uid, me);
            }
        }
        // `SpiderEffectsGroupData`: with no group data given, a new one.
        if let Some(GroupKind::Spider(effect)) = self.group_data().map(|g| g.kind) {
            if let Some(effect) = effect {
                self.living_add_effect(i, EffectInstance::new(effect, -1, 0));
            }
            return;
        }
        self.start_group(GroupData::new(GroupKind::Spider(None), None));
        if self.difficulty_id() == 3 {
            let p = self.entities[i].block_pos();
            let special = self.special_multiplier(p);
            // RANDOM: `random.nextFloat() < 0.1F * difficulty.getSpecialMultiplier()` on
            // `level.getRandom()`.
            if self.random.next_float() < 0.1 * special {
                // RANDOM: `setRandomEffect`: `random.nextInt(5)`.
                let effect = match self.random.next_int(5) {
                    0 | 1 => "minecraft:speed",
                    2 => "minecraft:strength",
                    3 => "minecraft:regeneration",
                    _ => "minecraft:invisibility",
                };
                self.start_group(GroupData::new(GroupKind::Spider(Some(effect)), None));
                self.living_add_effect(i, EffectInstance::new(effect, -1, 0));
            }
        }
    }
}

/// `!((Armadillo) entity).isScared()`.
fn armadillo_not_scared(sim: &Sim, j: usize) -> bool {
    !super::armadillo::is_scared(sim, j)
}

macro_rules! spider_kind {
    ($kind:ident, $cave:expr) => {
        impl MobKind for $kind {
            /// `Spider.registerGoals`.
            fn register_goals(&self, sim: &mut Sim, i: usize) {
                let float = FloatGoal::new(sim, i);
                let m = sim.mob_mut(i);
                m.goals.add(1, float);
                m.goals.add(
                    2,
                    AvoidEntityGoal::with(
                        EntityFilter::Type("minecraft:armadillo"),
                        armadillo_not_scared,
                        6.0,
                        1.0,
                        1.2,
                        no_creative_or_spectator,
                    ),
                );
                m.goals.add(3, LeapAtTargetGoal::new(0.4));
                m.goals.add(4, SpiderAttackGoal(MeleeAttackGoal::new(1.0, true)));
                m.goals.add(5, RandomStrollGoal::water_avoiding(0.8));
                m.goals.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
                m.goals.add(6, RandomLookAroundGoal::new());
                m.targets.add(1, HurtByTargetGoal::new(Vec::new()));
                m.targets.add(2, SpiderTargetGoal(NearestAttackableTargetGoal::new(EntityFilter::Player, true)));
                m.targets.add(
                    3,
                    SpiderTargetGoal(NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:iron_golem"), true)),
                );
            }

            fn new_ext(&self) -> Option<Box<dyn MobExt>> {
                Some(Box::new(SpiderExt { climbing: false }))
            }

            fn nav_kind(&self) -> NavKind {
                NavKind::WallClimber
            }

            /// `Spider.tick`: it climbs while it runs into a wall.
            fn tick_post(&self, sim: &mut Sim, i: usize) {
                let hit = sim.entities[i].horizontal_collision;
                if let Some(s) = sim.mob_ext_mut::<SpiderExt>(i) {
                    s.climbing = hit;
                }
            }

            fn on_climbable(&self, m: &crate::mob::MobState) -> Option<bool> {
                Some(m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<SpiderExt>()).is_some_and(|s| s.climbing))
            }

            fn can_be_affected(&self, _sim: &Sim, _i: usize, effect: &str) -> bool {
                effect != "minecraft:poison"
            }

            /// `Spider.finalizeSpawn`; a cave spider's returns at once, drawing nothing.
            fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
                if !$cave {
                    sim.spider_finalize_spawn(i, reason);
                }
            }

            /// `CaveSpider.doHurtTarget`: poison for 7 seconds on normal, 15 on hard.
            fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
                if !sim.mob_do_hurt_target_default(i, target) {
                    return false;
                }
                if $cave && sim.is_living(target) {
                    let secs = match sim.difficulty_id() {
                        2 => 7,
                        3 => 15,
                        _ => 0,
                    };
                    if secs > 0 {
                        sim.living_add_effect(target, EffectInstance::new("minecraft:poison", secs * 20, 0));
                    }
                }
                true
            }
        }
    };
}

spider_kind!(Spider, false);
spider_kind!(CaveSpider, true);

/// `Spider.SpiderAttackGoal`: a `MeleeAttackGoal(1.0, true)` that does not start with a rider
/// and may drop its target in the light.
#[derive(Clone, Debug)]
pub struct SpiderAttackGoal(pub MeleeAttackGoal);

impl Goal for SpiderAttackGoal {
    fn name(&self) -> &'static str {
        "SpiderAttackGoal"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn flags(&self) -> Flags {
        self.0.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_use(sim, me) && sim.entities[me].passengers.is_empty()
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let br = sim.entity_light_magic_value(me);
        // RANDOM: `this.mob.getRandom().nextInt(100) == 0`, only when bright.
        if br >= 0.5 && sim.entities[me].random.next_int(100) == 0 {
            sim.mob_set_target(me, None);
            return false;
        }
        self.0.can_continue_to_use(sim, me)
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.0.start(sim, me)
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.0.stop(sim, me)
    }
    fn requires_update_every_tick(&self) -> bool {
        self.0.requires_update_every_tick()
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.0.tick(sim, me)
    }
}

/// `Spider.SpiderTargetGoal`: a `NearestAttackableTargetGoal(mob, class, true)` only in the
/// dark.
#[derive(Clone, Debug)]
pub struct SpiderTargetGoal(pub NearestAttackableTargetGoal);

impl Goal for SpiderTargetGoal {
    fn name(&self) -> &'static str {
        "SpiderTargetGoal"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn flags(&self) -> Flags {
        self.0.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.entity_light_magic_value(me) >= 0.5 {
            return false;
        }
        self.0.can_use(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_continue_to_use(sim, me)
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.0.start(sim, me)
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.0.stop(sim, me)
    }
    fn requires_update_every_tick(&self) -> bool {
        self.0.requires_update_every_tick()
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.0.tick(sim, me)
    }
}
