use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, OneShot, Task, Trigger};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker, WalkTarget};
use crate::mob::using::crossbow_charge_duration;
use crate::mob::util::rotate_if_necessary;

pub type MobTest = fn(&mut Sim, usize) -> bool;
pub type TargetTest = fn(&mut Sim, usize, usize) -> bool;
/// Returns the target of the mob, if any.
pub type TargetFinder = fn(&mut Sim, usize) -> Option<usize>;

impl Sim {
    /// `BehaviorUtils.isWithinAttackRange`: a usable projectile weapon (`non_melee`) needs its
    /// `getDefaultProjectileRange` less the margin, anything else needs melee range.
    pub fn brain_within_attack_range(&mut self, me: usize, target: usize, non_melee: MobTest, margin: i32) -> bool {
        let range = match self.living(me).item(Slot::MainHand).map(|s| s.item.as_str()) {
            Some("minecraft:bow") => Some(15),
            Some("minecraft:crossbow") => Some(8),
            _ => None,
        };
        if let Some(range) = range
            && non_melee(self, me)
        {
            // `Entity.closerThan(other, distance)`.
            let d = (range - margin) as f64;
            return self.dist_sqr_between(me, target) < d * d;
        }
        self.mob_within_melee_range(me, target)
    }

    pub fn brain_entity(&self, me: usize, m: Memory) -> Option<usize> {
        self.brain_of(me)?.get_entity(m).and_then(|u| self.index_of(u))
    }
}

/// `Mob.canUseNonMeleeWeapon` is false by default.
pub fn never(_sim: &mut Sim, _me: usize) -> bool {
    false
}

/// Runs only for a mob without an attack target.
#[derive(Clone, Debug)]
pub struct StartAttacking {
    pub can_attack: MobTest,
    pub finder: TargetFinder,
}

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
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::CantReachWalkTargetSince, MemoryStatus::Registered),
        ];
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

/// Forgets a target that is dead, gone, not attackable, unreached for 200 ticks or named by
/// `stop_when`.
#[derive(Clone, Debug)]
pub struct StopAttackingIfTargetInvalid {
    pub stop_when: TargetTest,
    /// The target is `None` when it is gone. This runs before the memory is erased.
    pub on_erased: fn(&mut Sim, usize, Option<usize>),
    pub can_grow_tired: bool,
}

pub fn stop_attacking_if_target_invalid(
    stop_when: TargetTest,
    on_erased: fn(&mut Sim, usize, Option<usize>),
    can_grow_tired: bool,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StopAttackingIfTargetInvalid { stop_when, on_erased, can_grow_tired })
}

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
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValuePresent),
            (Memory::CantReachWalkTargetSince, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let target = sim.brain_entity(me, Memory::AttackTarget);
        let tired = self.can_grow_tired
            && sim.brain(me).get_long(Memory::CantReachWalkTargetSince).is_some_and(|since| time - since > 200);
        // The game keeps the object of a target that is gone, which then counts as not alive.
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

#[derive(Clone, Debug)]
pub struct MeleeAttack {
    pub can_attack: MobTest,
    pub cooldown: i32,
    /// `isHoldingUsableNonMeleeWeapon`, which is [`never`] for most mobs.
    pub non_melee: MobTest,
}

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
        // `swingForAttack(MAIN_HAND)` only animates the arm.
        sim.mob_do_hurt_target(me, t);
        if let Some(b) = sim.brain_of_mut(me) {
            b.set_with_expiry(Memory::AttackCoolingDown, MemoryValue::Bool(true), self.cooldown as i64);
        }
        true
    }
}

/// Walks to an attack target out of reach, and stops walking within reach.
#[derive(Clone, Debug)]
pub struct SetWalkTargetFromAttackTargetIfTargetOutOfReach {
    /// The speed for the mob.
    pub speed: fn(&Sim, usize) -> f32,
    pub non_melee: MobTest,
}

/// `speed` is the `Function<LivingEntity, Float>` form; a constant function covers the float form.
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
                    && sim.brain_within_attack_range(me, t, self.non_melee, 1)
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

/// Moves back from a visible attack target that is too close.
#[derive(Clone, Debug)]
pub struct BackUpIfTooClose {
    pub too_close: i32,
    pub strafe_speed: f32,
}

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
        let steered = sim.mob_steered(me);
        sim.mob_mut(steered).move_control.strafe(-self.strafe_speed, 0.0);
        let l = sim.living_mut(me);
        l.y_rot = rotate_if_necessary(l.y_rot, l.y_head_rot, 0.0);
        true
    }
}

/// A dead player is forgiven only with the game rule `forgive_dead_players`.
#[derive(Clone, Debug)]
pub struct StopBeingAngryIfTargetDead;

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
        // `level.getEntity(uuid)` does not find a removed entity.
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

impl Sim {
    pub fn brain_other_target_much_further(&self, me: usize, other: usize, how_much: f64) -> bool {
        let Some(current) = self.brain_entity(me, Memory::AttackTarget) else { return false };
        let to_current = self.dist_sqr_between(me, current);
        let to_other = self.dist_sqr_between(me, other);
        to_other > to_current + how_much * how_much
    }

    /// `BehaviorUtils.throwItem` with its default speed and height offset.
    pub fn behavior_throw_item(&mut self, i: usize, st: crate::world::Stack, target: [f64; 3]) {
        self.behavior_throw_item_with(i, st, target, [0.3; 3], 0.3);
    }

    /// Returns `second` when the two are equally near.
    pub fn brain_nearest_target(&self, me: usize, first: Option<usize>, second: usize) -> usize {
        match first {
            Some(a) if self.dist_sqr_between(me, a) < self.dist_sqr_between(me, second) => a,
            _ => second,
        }
    }
}

/// Remembers where the attack target died for `duration` ticks. It forgets the target and the
/// anger, except for a player when `forgive_dead_players` is off.
#[derive(Clone, Debug)]
pub struct StartCelebratingIfTargetDead {
    pub duration: i32,
    /// Takes the mob and the dead target.
    pub dance: TargetTest,
}

pub fn start_celebrating_if_target_dead(duration: i32, dance: TargetTest) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StartCelebratingIfTargetDead { duration, dance })
}

impl Trigger for StartCelebratingIfTargetDead {
    fn name(&self) -> &'static str {
        "StartCelebratingIfTargetDead"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::AngryAt, Memory::CelebrateLocation, Memory::Dancing]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValuePresent),
            (Memory::AngryAt, MemoryStatus::Registered),
            (Memory::CelebrateLocation, MemoryStatus::ValueAbsent),
            (Memory::Dancing, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        // A target that is gone did not die within sight.
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        if !sim.is_living(t) || !sim.living(t).dead_or_dying() {
            return false;
        }
        if (self.dance)(sim, me, t) {
            sim.brain_mut(me).set_with_expiry(Memory::Dancing, MemoryValue::Bool(true), self.duration as i64);
        }
        let at = sim.entities[t].block_pos();
        sim.brain_mut(me).set_with_expiry(Memory::CelebrateLocation, MemoryValue::Pos(at), self.duration as i64);
        if !sim.is_player(t) || sim.rule_on("forgive_dead_players", true) {
            let b = sim.brain_mut(me);
            b.erase(Memory::AttackTarget);
            b.erase(Memory::AngryAt);
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossbowAttackState {
    Uncharged,
    Charging,
    Charged,
    ReadyToAttack,
}

/// The mob charges its crossbow, waits 20 to 39 ticks and shoots with a power of 1.
#[derive(Clone, Debug)]
pub struct CrossbowAttack {
    pub state: CrossbowAttackState,
    attack_delay: i32,
    /// `isHoldingUsableNonMeleeWeapon`, which `isWithinAttackRange` asks.
    pub non_melee: MobTest,
}

/// Lasts at most 1200 ticks.
pub fn crossbow_attack(non_melee: MobTest) -> Box<dyn BehaviorControl> {
    let entry =
        vec![(Memory::LookTarget, MemoryStatus::Registered), (Memory::AttackTarget, MemoryStatus::ValuePresent)];
    let t = CrossbowAttack { state: CrossbowAttackState::Uncharged, attack_delay: 0, non_melee };
    Behavior::new(t, entry, 1200, 1200).boxed()
}

impl Task for CrossbowAttack {
    fn name(&self) -> &'static str {
        "CrossbowAttack"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        let uid = sim.entities[t].uid;
        sim.mob_is_holding(me, "minecraft:crossbow")
            && sim.visible_contains(me, uid)
            && sim.brain_within_attack_range(me, t, self.non_melee, 0)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).has_memory(Memory::AttackTarget) && self.check_extra_start_conditions(sim, me)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let uid = sim.entities[t].uid;
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        let kind = sim.mob_kind(me);
        match self.state {
            CrossbowAttackState::Uncharged => {
                let hand = sim.mob_weapon_hand(me, "minecraft:crossbow");
                sim.mob_start_using_item(me, hand);
                self.state = CrossbowAttackState::Charging;
                kind.set_charging_crossbow(sim, me, true);
            }
            CrossbowAttackState::Charging => {
                if !sim.mob_is_using_item(me) {
                    self.state = CrossbowAttackState::Uncharged;
                }
                let pull = sim.mob_ticks_using_item(me);
                let used = sim.mob_use_item(me).cloned();
                if pull >= crossbow_charge_duration(sim, me, used.as_ref()) {
                    sim.mob_release_using_item(me);
                    self.state = CrossbowAttackState::Charged;
                    self.attack_delay = 20 + sim.entities[me].random.next_int(20);
                    kind.set_charging_crossbow(sim, me, false);
                }
            }
            CrossbowAttackState::Charged => {
                self.attack_delay -= 1;
                if self.attack_delay == 0 {
                    self.state = CrossbowAttackState::ReadyToAttack;
                }
            }
            CrossbowAttackState::ReadyToAttack => {
                kind.perform_ranged_attack(sim, me, t, 1.0);
                self.state = CrossbowAttackState::Uncharged;
            }
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if sim.mob_is_using_item(me) {
            sim.mob_stop_using_item(me);
        }
        if sim.mob_is_holding(me, "minecraft:crossbow") {
            let kind = sim.mob_kind(me);
            kind.set_charging_crossbow(sim, me, false);
            // The game clears `CHARGED_PROJECTILES` of the item in use, which is empty by now.
        }
    }
}
