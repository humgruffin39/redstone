//! Fighting behaviors: `StartAttacking`, `StopAttackingIfTargetInvalid`, `MeleeAttack`,
//! `SetWalkTargetFromAttackTargetIfTargetOutOfReach`, `BackUpIfTooClose`,
//! `StopBeingAngryIfTargetDead`, and `BehaviorUtils.isWithinAttackRange`.
//!
//! The callbacks the Java takes as lambdas are function pointers here, given the simulator and
//! the mob (and the target where the Java gives one).

use crate::Sim;
use crate::mob::brain::behavior::{BehaviorControl, OneShot, Trigger};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker, WalkTarget};
use crate::mob::util::rotate_if_necessary;

/// A test of the mob alone.
pub type MobTest = fn(&mut Sim, usize) -> bool;
/// A test of the mob and another entity.
pub type TargetTest = fn(&mut Sim, usize, usize) -> bool;
/// A target finder: the mob's target, if any.
pub type TargetFinder = fn(&mut Sim, usize) -> Option<usize>;

impl Sim {
    /// `BehaviorUtils.isWithinAttackRange(body, target, margin)`: a mob with a projectile weapon
    /// it can use (`canUseNonMeleeWeapon`, which `non_melee` answers) needs the weapon's range
    /// less the margin, which the simulator does not know (noted); others need melee range.
    pub fn brain_within_attack_range(&mut self, me: usize, target: usize, non_melee: MobTest) -> bool {
        if non_melee(self, me) {
            let p = self.entities[me].block_pos();
            self.note(p, "a mob with a projectile weapon judges its range by the weapon, which the simulator does not copy");
        }
        self.mob_within_melee_range(me, target)
    }

    /// The entity a memory names, if it is still there.
    pub fn brain_entity(&self, me: usize, m: Memory) -> Option<usize> {
        self.brain_of(me)?.get_entity(m).and_then(|u| self.index_of(u))
    }
}

/// No mob holds a usable non-melee weapon (`Mob.canUseNonMeleeWeapon` is false by default).
pub fn never(_sim: &mut Sim, _me: usize) -> bool {
    false
}

/// `StartAttacking`: with no attack target, takes the one the finder gives if the mob may.
#[derive(Clone, Debug)]
pub struct StartAttacking {
    /// `canAttackPredicate`.
    pub can_attack: MobTest,
    /// `targetFinderFunction`.
    pub finder: TargetFinder,
}

/// `StartAttacking.create(canAttackPredicate, targetFinderFunction)`.
pub fn start_attacking(can_attack: MobTest, finder: TargetFinder) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StartAttacking { can_attack, finder })
}

impl Trigger for StartAttacking {
    fn name(&self) -> &'static str {
        "StartAttacking"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::CantReachWalkTargetSince]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds =
            [(Memory::AttackTarget, MemoryStatus::ValueAbsent), (Memory::CantReachWalkTargetSince, MemoryStatus::Registered)];
        if !sim.brain(me).check_all(&conds) || !(self.can_attack)(sim, me) {
            return false;
        }
        let Some(t) = (self.finder)(sim, me) else { return false };
        if !sim.can_attack(me, t) {
            return false;
        }
        let uid = sim.entities[t].uid;
        let b = sim.brain_mut(me);
        b.set(Memory::AttackTarget, MemoryValue::Entity(uid));
        b.erase(Memory::CantReachWalkTargetSince);
        true
    }
}

/// `StopAttackingIfTargetInvalid`: forgets an attack target it may no longer attack, that is
/// dead or gone, that it has not reached for 200 ticks (if it can tire of that), or that the
/// stop condition names, calling back first.
#[derive(Clone, Debug)]
pub struct StopAttackingIfTargetInvalid {
    /// `stopAttackingWhen`: given the simulator, the mob and the target.
    pub stop_when: TargetTest,
    /// `onTargetErased`: given the simulator, the mob and the target (if it is still there).
    pub on_erased: fn(&mut Sim, usize, Option<usize>),
    pub can_grow_tired: bool,
}

/// `StopAttackingIfTargetInvalid.create(stopAttackingWhen, onTargetErased,
/// canGrowTiredOfTryingToReachTarget)`.
pub fn stop_attacking_if_target_invalid(
    stop_when: TargetTest,
    on_erased: fn(&mut Sim, usize, Option<usize>),
    can_grow_tired: bool,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StopAttackingIfTargetInvalid { stop_when, on_erased, can_grow_tired })
}

/// `StopAttackingIfTargetInvalid.create()`.
pub fn stop_attacking_if_target_invalid_default() -> Box<dyn BehaviorControl> {
    stop_attacking_if_target_invalid(|_, _, _| false, |_, _, _| {}, true)
}

impl Trigger for StopAttackingIfTargetInvalid {
    fn name(&self) -> &'static str {
        "StopAttackingIfTargetInvalid"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::CantReachWalkTargetSince]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let conds =
            [(Memory::AttackTarget, MemoryStatus::ValuePresent), (Memory::CantReachWalkTargetSince, MemoryStatus::Registered)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let target = sim.brain_entity(me, Memory::AttackTarget);
        let tired = self.can_grow_tired
            && sim.brain(me).get_long(Memory::CantReachWalkTargetSince).is_some_and(|since| time - since > 200);
        // A target that is gone is not alive.
        let keep = match target {
            Some(t) => sim.can_attack(me, t) && !tired && sim.is_alive(t) && !(self.stop_when)(sim, me, t),
            None => false,
        };
        if !keep {
            (self.on_erased)(sim, me, target);
            sim.brain_mut(me).erase(Memory::AttackTarget);
        }
        true
    }
}

/// `MeleeAttack`: hits a visible attack target within reach, then cools down.
#[derive(Clone, Debug)]
pub struct MeleeAttack {
    pub can_attack: MobTest,
    pub cooldown: i32,
    /// `isHoldingUsableNonMeleeWeapon`.
    pub non_melee: MobTest,
}

/// `MeleeAttack.create(canAttackPredicate, cooldownBetweenAttacks)`; `non_melee` answers
/// `isHoldingUsableNonMeleeWeapon` ([`never`] for most mobs).
pub fn melee_attack(can_attack: MobTest, cooldown: i32, non_melee: MobTest) -> Box<dyn BehaviorControl> {
    OneShot::boxed(MeleeAttack { can_attack, cooldown, non_melee })
}

impl Trigger for MeleeAttack {
    fn name(&self) -> &'static str {
        "MeleeAttack"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::AttackTarget, Memory::AttackCoolingDown, Memory::NearestVisibleLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::AttackTarget, MemoryStatus::ValuePresent),
            (Memory::AttackCoolingDown, MemoryStatus::ValueAbsent),
            (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        let uid = sim.entities[t].uid;
        if !((self.can_attack)(sim, me)
            && !(self.non_melee)(sim, me)
            && sim.mob_within_melee_range(me, t)
            && sim.visible_contains(me, uid))
        {
            return false;
        }
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        // `swingForAttack(MAIN_HAND)`: only the arm's animation.
        sim.mob_do_hurt_target(me, t);
        if let Some(b) = sim.brain_of_mut(me) {
            b.set_with_expiry(Memory::AttackCoolingDown, MemoryValue::Bool(true), self.cooldown as i64);
        }
        true
    }
}

/// `SetWalkTargetFromAttackTargetIfTargetOutOfReach`: walks to an attack target out of reach
/// (or not visible), and stops walking when it is within reach.
#[derive(Clone, Debug)]
pub struct SetWalkTargetFromAttackTargetIfTargetOutOfReach {
    /// `speedModifier`, given the simulator and the mob.
    pub speed: fn(&Sim, usize) -> f32,
    pub non_melee: MobTest,
}

/// `SetWalkTargetFromAttackTargetIfTargetOutOfReach.create(speedModifier)`: `speed` gives the
/// speed for the mob (the `Function<LivingEntity, Float>` form; return a constant for a float).
pub fn set_walk_target_from_attack_target_if_target_out_of_reach(
    speed: fn(&Sim, usize) -> f32,
    non_melee: MobTest,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetWalkTargetFromAttackTargetIfTargetOutOfReach { speed, non_melee })
}

impl Trigger for SetWalkTargetFromAttackTargetIfTargetOutOfReach {
    fn name(&self) -> &'static str {
        "SetWalkTargetFromAttackTargetIfTargetOutOfReach"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, Memory::LookTarget, Memory::AttackTarget, Memory::NearestVisibleLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::WalkTarget, MemoryStatus::Registered),
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::AttackTarget, MemoryStatus::ValuePresent),
            (Memory::NearestVisibleLivingEntities, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(uid) = sim.brain(me).get_entity(Memory::AttackTarget) else { return false };
        let in_reach = match sim.index_of(uid) {
            Some(t) => {
                sim.brain(me).has_memory(Memory::NearestVisibleLivingEntities)
                    && sim.visible_contains(me, uid)
                    && sim.brain_within_attack_range(me, t, self.non_melee)
            }
            None => false,
        };
        if in_reach {
            sim.brain_mut(me).erase(Memory::WalkTarget);
        } else {
            let speed = (self.speed)(sim, me);
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
            let w = WalkTarget { target: PositionTracker::entity(uid, false), speed, close_enough: 0 };
            b.set(Memory::WalkTarget, MemoryValue::Walk(w));
        }
        true
    }
}

/// `BackUpIfTooClose`: strafes back from a visible attack target that is too close.
#[derive(Clone, Debug)]
pub struct BackUpIfTooClose {
    pub too_close: i32,
    pub strafe_speed: f32,
}

/// `BackUpIfTooClose.create(tooCloseDistance, strafeSpeed)`.
pub fn back_up_if_too_close(too_close: i32, strafe_speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(BackUpIfTooClose { too_close, strafe_speed })
}

impl Trigger for BackUpIfTooClose {
    fn name(&self) -> &'static str {
        "BackUpIfTooClose"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, Memory::LookTarget, Memory::AttackTarget, Memory::NearestVisibleLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::AttackTarget, MemoryStatus::ValuePresent),
            (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        let uid = sim.entities[t].uid;
        if !(sim.closer_than(t, me, self.too_close as f64) && sim.visible_contains(me, uid)) {
            return false;
        }
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        sim.mob_mut(me).move_control.strafe(-self.strafe_speed, 0.0);
        let l = sim.living_mut(me);
        l.y_rot = rotate_if_necessary(l.y_rot, l.y_head_rot, 0.0);
        true
    }
}

/// `StopBeingAngryIfTargetDead`: forgets anger at an entity that is dead or dying (a player
/// only if `forgive_dead_players` is on).
#[derive(Clone, Debug)]
pub struct StopBeingAngryIfTargetDead;

/// `StopBeingAngryIfTargetDead.create()`.
pub fn stop_being_angry_if_target_dead() -> Box<dyn BehaviorControl> {
    OneShot::boxed(StopBeingAngryIfTargetDead)
}

impl Trigger for StopBeingAngryIfTargetDead {
    fn name(&self) -> &'static str {
        "StopBeingAngryIfTargetDead"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AngryAt]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::AngryAt, MemoryStatus::ValuePresent) {
            return false;
        }
        // `level.getEntity(uuid)`: an entity removed is not found.
        if let Some(t) = sim.brain_entity(me, Memory::AngryAt)
            && sim.is_living(t)
            && sim.living(t).dead_or_dying()
            && (!sim.is_player(t) || sim.rule_on("forgive_dead_players", true))
        {
            sim.brain_mut(me).erase(Memory::AngryAt);
        }
        true
    }
}
