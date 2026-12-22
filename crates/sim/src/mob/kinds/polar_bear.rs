//! `PolarBear`: a neutral animal that wanders and follows its parents; an adult rears up,
//! warns and attacks whoever hurts it (a hurt cub calls the adults instead), players near its
//! cubs, players it is angry at, and foxes.

use super::farm_util::{alert_others, target_can_continue};
use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    FloatGoal, FollowParentGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    PanicGoal, RandomLookAroundGoal, RandomStrollGoal, ResetUniversalAngerTargetGoal, TargetGoal,
};
use crate::mob::sensing::{Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, reduced_tick_delay};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions};
use std::any::Any;

/// `minecraft:polar_bear`.
#[derive(Debug)]
pub struct PolarBear;

/// What a `PolarBear` keeps: `warningSoundTicks` and `DATA_STANDING_ID`.
#[derive(Clone, Debug)]
pub struct PolarBearExt {
    pub warning_sound_ticks: i32,
    pub standing: bool,
}

impl MobExt for PolarBearExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &PolarBearExt {
    sim.mob_ext::<PolarBearExt>(i).expect("a polar bear")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut PolarBearExt {
    sim.mob_ext_mut::<PolarBearExt>(i).expect("a polar bear")
}

/// `this::isAngryAt`, the selector of the angry player target goal.
fn angry_at(sim: &Sim, me: Option<usize>, t: usize) -> bool {
    me.is_some_and(|m| sim.neutral_angry_at(m, t))
}

/// `(target, level) -> !this.isBaby()`, the selector of the fox target goal.
fn not_baby(sim: &Sim, me: Option<usize>, _t: usize) -> bool {
    me.is_some_and(|m| !sim.living(m).is_baby())
}

/// `playWarningSound`: `makeSound`, whose pitch is drawn, at most every 40 ticks.
fn play_warning_sound(sim: &mut Sim, i: usize) {
    if ext(sim, i).warning_sound_ticks <= 0 {
        // RANDOM: `makeSound(POLAR_BEAR_WARNING)`: `getVoicePitch()`.
        sim.voice_pitch(i);
        ext_mut(sim, i).warning_sound_ticks = 40;
    }
}

impl MobKind for PolarBear {
    /// `PolarBear.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(1, PolarBearMeleeAttackGoal { base: MeleeAttackGoal::new(1.25, true) });
        m.goals.add(1, PolarBearPanicGoal { base: PanicGoal::new(2.0) });
        m.goals.add(4, FollowParentGoal::new(1.25));
        m.goals.add(5, RandomStrollGoal::new(1.0));
        m.goals.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        m.goals.add(7, RandomLookAroundGoal::new());
        m.targets.add(1, PolarBearHurtByTargetGoal { base: HurtByTargetGoal::new(vec![]) });
        m.targets.add(2, PolarBearAttackPlayersGoal::new());
        m.targets.add(3, NearestAttackableTargetGoal::with(EntityFilter::Player, 10, true, false, Some(angry_at)));
        m.targets.add(4, NearestAttackableTargetGoal::with(EntityFilter::Class("Fox"), 10, true, true, Some(not_baby)));
        m.targets.add(5, ResetUniversalAngerTargetGoal::new(false));
    }

    /// `PolarBear.finalizeSpawn`: every bear of a group but the first is a cub.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: crate::SpawnReason) {
        sim.default_group(Some(1.0));
        sim.mob_finalize_spawn(i, reason);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(PolarBearExt { warning_sound_ticks: 0, standing: false }))
    }

    /// `PolarBear.tick` after `super.tick()`: the warning sound's cooldown, and the anger.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if ext(sim, i).warning_sound_ticks > 0 {
            ext_mut(sim, i).warning_sound_ticks -= 1;
        }
        sim.neutral_update_persistent_anger(i, true);
    }

    /// `PolarBear.startPersistentAngerTimer`: 20 to 39 seconds.
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `PERSISTENT_ANGER_TIME.sample(this.random)`: `UniformInt(400, 780)`,
        // `random.nextInt(381) + 400`.
        let t = sim.entities[i].random.next_int(381) + 400;
        sim.neutral_set_time_to_remain_angry(i, t as i64);
    }

    /// `getWaterSlowDown`: it swims well.
    fn water_slow_down(&self) -> f32 {
        0.98
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.7, 0.7, 0.34375))
    }

    /// `PolarBear.getBreedOffspring`.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let uid = sim.summon_mob("minecraft:polar_bear", at, &MobOptions { reason: None, ..Default::default() })?;
        sim.index_of(uid)
    }
}

/// The `PanicGoal` of a polar bear: a cub panics at what any animal would, an adult only at fire
/// and the like.
#[derive(Clone, Debug)]
struct PolarBearPanicGoal {
    base: PanicGoal,
}

impl Goal for PolarBearPanicGoal {
    goal_basics!("PanicGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn is_panic(&self) -> bool {
        true
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.causes = if sim.living(me).is_baby() {
            "minecraft:panic_causes"
        } else {
            "minecraft:panic_environmental_causes"
        };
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
}

/// `PolarBear.PolarBearMeleeAttackGoal`: closing in, the bear rears up and warns before each
/// bite, and drops down when it bites or its target gets away.
#[derive(Clone, Debug)]
struct PolarBearMeleeAttackGoal {
    base: MeleeAttackGoal,
}

impl PolarBearMeleeAttackGoal {
    /// `resetAttackCooldown`.
    fn reset_attack_cooldown(&mut self) {
        self.base.ticks_until_next_attack = adjusted_tick_delay(true, 20);
    }

    /// `PolarBearMeleeAttackGoal.checkAndPerformAttack`.
    fn check_and_perform_attack(&mut self, sim: &mut Sim, me: usize, t: usize) {
        let time = self.base.ticks_until_next_attack <= 0;
        if time && sim.mob_within_melee_range(me, t) && sim.mob_has_line_of_sight(me, t) {
            self.reset_attack_cooldown();
            sim.mob_do_hurt_target(me, t);
            ext_mut(sim, me).standing = false;
        } else {
            let w = sim.entities[t].size().0 + 3.0;
            if sim.dist_sqr_between(me, t) < (w * w) as f64 {
                if self.base.ticks_until_next_attack <= 0 {
                    ext_mut(sim, me).standing = false;
                    self.reset_attack_cooldown();
                }
                if self.base.ticks_until_next_attack <= 10 {
                    ext_mut(sim, me).standing = true;
                    play_warning_sound(sim, me);
                }
            } else {
                self.reset_attack_cooldown();
                ext_mut(sim, me).standing = false;
            }
        }
    }
}

impl Goal for PolarBearMeleeAttackGoal {
    goal_basics!("PolarBearMeleeAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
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
        ext_mut(sim, me).standing = false;
        self.base.stop(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    /// `MeleeAttackGoal.tick` with this goal's `checkAndPerformAttack`: the base goal runs with
    /// its cooldown held up so that its own check does nothing (it is the last thing it does, and
    /// tests the cooldown first), then the cooldown counts down and this goal checks.
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        let cooldown = self.base.ticks_until_next_attack;
        self.base.ticks_until_next_attack = i32::MAX;
        self.base.tick(sim, me);
        self.base.ticks_until_next_attack = (cooldown - 1).max(0);
        if sim.entities[me].alive && sim.entities[t].alive {
            self.check_and_perform_attack(sim, me, t);
        }
    }
}

/// `PolarBear.PolarBearHurtByTargetGoal`: a hurt cub calls the adult bears around instead of
/// fighting.
#[derive(Clone, Debug)]
struct PolarBearHurtByTargetGoal {
    base: HurtByTargetGoal,
}

impl Goal for PolarBearHurtByTargetGoal {
    goal_basics!("PolarBearHurtByTargetGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        if sim.living(me).is_baby() {
            // `alertOthers`, whose `alertOther` takes only adult polar bears.
            alert_others(sim, me, |sim, other| !sim.living(other).is_baby());
            self.base.stop(sim, me);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `PolarBear.PolarBearAttackPlayersGoal`: an adult with a cub within 8 blocks goes for the
/// nearest player within half its follow range.
#[derive(Clone, Debug)]
struct PolarBearAttackPlayersGoal {
    base: TargetGoal,
    random_interval: i32,
    target: Option<u64>,
    unseen_ticks: i32,
}

impl PolarBearAttackPlayersGoal {
    /// `new NearestAttackableTargetGoal(this, Player.class, 20, true, true, null)`.
    fn new() -> PolarBearAttackPlayersGoal {
        PolarBearAttackPlayersGoal {
            base: TargetGoal::new(true, true),
            random_interval: reduced_tick_delay(20),
            target: None,
            unseen_ticks: 0,
        }
    }

    /// `getFollowDistance`: half the follow range.
    fn follow_distance(sim: &Sim, me: usize) -> f64 {
        TargetGoal::follow_distance(sim, me) * 0.5
    }
}

impl Goal for PolarBearAttackPlayersGoal {
    goal_basics!("PolarBearAttackPlayersGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.living(me).is_baby() {
            return false;
        }
        // `NearestAttackableTargetGoal.canUse`.
        // RANDOM: `this.mob.getRandom().nextInt(this.randomInterval) != 0`.
        if self.random_interval > 0 && sim.entities[me].random.next_int(self.random_interval) != 0 {
            return false;
        }
        let t = Targeting::combat().range(PolarBearAttackPlayersGoal::follow_distance(sim, me));
        let p = sim.entities[me].pos;
        let at = [p[0], sim.eye_y(me), p[2]];
        let found = sim.nearest_player_targeted(&t, Some(me), at);
        self.target = found.map(|j| sim.entities[j].uid);
        if self.target.is_none() {
            return false;
        }
        let area = inflate(&sim.entities[me].aabb(), 8.0, 4.0, 8.0);
        sim.living_in(&area, EntityFilter::Type("minecraft:polar_bear")).into_iter().any(|j| sim.living(j).is_baby())
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let follow = PolarBearAttackPlayersGoal::follow_distance(sim, me);
        target_can_continue(sim, me, self.base.target_mob, follow, true, &mut self.unseen_ticks)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = self.target.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, t);
        self.base.start();
        self.unseen_ticks = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

impl Sim {
    /// Whether polar bear `uid` stands on its hind legs, and its warning sound's cooldown.
    pub fn polar_bear_state(&self, uid: u64) -> Option<(bool, i32)> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        let e = self.mob_ext::<PolarBearExt>(i)?;
        Some((e.standing, e.warning_sound_ticks))
    }
}
