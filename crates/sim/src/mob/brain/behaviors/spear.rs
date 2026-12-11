//! Spears in a brain (piglins): `SpearApproach`, `SpearAttack` and `SpearRetreat`, which take
//! turns by `SPEAR_STATUS`; and what they share with `SpearUseGoal`.

use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, Task};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker, SpearStatus};

/// `KineticWeapon.computeDamageUseDuration` of a spear: `(int)(delay * 20)` plus
/// `(int)(damageTime * 20)`, from `Items`' `spear(...)` arguments; `None` for an item with no
/// `KINETIC_WEAPON`.
pub fn kinetic_weapon_use_duration(item: &str) -> Option<i32> {
    let (delay, damage_time): (f32, f32) = match item {
        "minecraft:wooden_spear" => (0.75, 15.0),
        "minecraft:stone_spear" => (0.7, 13.75),
        "minecraft:copper_spear" => (0.65, 12.5),
        "minecraft:iron_spear" => (0.6, 11.25),
        "minecraft:golden_spear" => (0.7, 13.75),
        "minecraft:diamond_spear" => (0.5, 10.0),
        "minecraft:netherite_spear" => (0.4, 8.75),
        _ => return None,
    };
    Some((delay * 20.0) as i32 + (damage_time * 20.0) as i32)
}

impl Sim {
    /// Whether mob `i`'s main hand holds an item with `KINETIC_WEAPON` (a spear).
    pub fn mob_holds_kinetic_weapon(&self, i: usize) -> bool {
        self.living(i).item(Slot::MainHand).is_some_and(|s| kinetic_weapon_use_duration(&s.item).is_some())
    }

    /// `getRootVehicle() instanceof Mob m ? m.chargeSpeedModifier() : 1.0F`.
    pub fn root_vehicle_charge_speed(&self, i: usize) -> f32 {
        let mut k = i;
        while let Some(v) = self.entities[k].vehicle.and_then(|u| self.index_of(u)) {
            k = v;
        }
        if k != i && self.is_mob(k) { self.mob_kind(k).charge_speed_modifier(self, k) } else { 1.0 }
    }

    /// `LandRandomPos.getPosAway(mob, min, max, 7, from)`, from the mob's generator.
    pub fn spear_pos_away(&mut self, me: usize, min: f64, max: f64, from: [f64; 3]) -> Option<[f64; 3]> {
        self.with_nav(me, |s, nav, pm, r| {
            crate::path::land_pos_away_between(s, pm, nav, r, min, max, 7, from, &mut |p| s.walk_target_value(me, p) as f64)
        })
    }

    fn spear_status(&self, me: usize) -> Option<i32> {
        self.brain(me).get_int(Memory::SpearStatus)
    }

    fn spear_able_to_attack(&self, me: usize) -> Option<usize> {
        self.brain_entity(me, Memory::AttackTarget).filter(|_| self.mob_holds_kinetic_weapon(me))
    }

    fn spear_look_at(&mut self, me: usize, t: usize) {
        let uid = self.entities[t].uid;
        self.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
    }
}

/// `SpearApproach`: with a spear and an attack target, it walks up to the target until it is
/// within `approachDistance`, then sets the status to charging.
#[derive(Clone, Debug)]
pub struct SpearApproach {
    pub speed: f64,
    pub approach_distance_sq: f32,
}

/// `new SpearApproach(speedModifierWhenRepositioning, approachDistance)`: `Behavior`'s default 60
/// ticks, but it never times out.
pub fn spear_approach(speed: f64, approach_distance: f32) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::SpearStatus, MemoryStatus::ValueAbsent)];
    let t = SpearApproach { speed, approach_distance_sq: approach_distance * approach_distance };
    Behavior::new(t, entry, 60, 60).boxed()
}

impl Task for SpearApproach {
    fn name(&self) -> &'static str {
        "SpearApproach"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.spear_able_to_attack(me).is_some() && !sim.mob_is_using_item(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.mob_mut(me).aggressive = true;
        sim.brain_mut(me).set(Memory::SpearStatus, MemoryValue::Int(SpearStatus::Approach as i32));
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(t) = sim.spear_able_to_attack(me) else { return false };
        sim.dist_sqr_between(me, t) > self.approach_distance_sq as f64
    }

    fn times_out(&self) -> bool {
        false
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let speed = sim.root_vehicle_charge_speed(me) as f64;
        sim.spear_look_at(me, t);
        sim.mob_move_to_entity(me, t, speed * self.speed);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.mob_nav_stop(me);
        sim.brain_mut(me).set(Memory::SpearStatus, MemoryValue::Int(SpearStatus::Charging as i32));
    }
}

/// `SpearAttack`: charging, it holds the spear down for the weapon's time and runs at the
/// target, then off to a point six or seven blocks past it, and again; then it retreats.
#[derive(Clone, Debug)]
pub struct SpearAttack {
    pub charging_speed: f64,
    pub repositioning_speed: f64,
    pub in_range_radius_sq: f32,
}

/// `new SpearAttack(speedWhenCharging, speedWhenRepositioning, targetInRangeRadius)`: never
/// times out.
pub fn spear_attack(charging_speed: f64, repositioning_speed: f64, in_range_radius: f32) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::SpearStatus, MemoryStatus::ValuePresent)];
    let t = SpearAttack { charging_speed, repositioning_speed, in_range_radius_sq: in_range_radius * in_range_radius };
    Behavior::new(t, entry, 60, 60).boxed()
}

impl Task for SpearAttack {
    fn name(&self) -> &'static str {
        "SpearAttack"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.spear_status(me).unwrap_or(SpearStatus::Approach as i32) == SpearStatus::Charging as i32
            && sim.spear_able_to_attack(me).is_some()
            && !sim.mob_is_using_item(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.mob_mut(me).aggressive = true;
        let item = sim.living(me).item(Slot::MainHand).map(|s| s.item.clone()).unwrap_or_default();
        let duration = kinetic_weapon_use_duration(&item).unwrap_or(0);
        let b = sim.brain_mut(me);
        b.set(Memory::SpearEngageTime, MemoryValue::Int(duration));
        b.erase(Memory::SpearChargePosition);
        sim.mob_start_using_item(me, Slot::MainHand);
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).get_int(Memory::SpearEngageTime).unwrap_or(0) > 0 && sim.spear_able_to_attack(me).is_some()
    }

    fn times_out(&self) -> bool {
        false
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let dist_sqr = sim.dist_sqr_between(me, t);
        let speed = sim.root_vehicle_charge_speed(me) as f64;
        let mount = if sim.entities[me].vehicle.is_some() { 2.0 } else { 0.0 };
        sim.spear_look_at(me, t);
        let engage = sim.brain(me).get_int(Memory::SpearEngageTime).unwrap_or(0);
        sim.brain_mut(me).set(Memory::SpearEngageTime, MemoryValue::Int(engage - 1));
        let away = match sim.brain(me).get(Memory::SpearChargePosition) {
            Some(MemoryValue::Vec3(v)) => Some(*v),
            _ => None,
        };
        if let Some(a) = away {
            sim.mob_move_to(me, a, speed * self.repositioning_speed);
            if sim.mob_nav_done(me) {
                sim.brain_mut(me).erase(Memory::SpearChargePosition);
            }
        } else {
            sim.mob_move_to_entity(me, t, speed * self.charging_speed);
            if dist_sqr < self.in_range_radius_sq as f64 || sim.mob_nav_done(me) {
                let d = dist_sqr.sqrt();
                let tp = sim.entities[t].pos;
                let p = sim.spear_pos_away(me, 6.0 + mount - d, 7.0 + mount - d, tp);
                sim.brain_mut(me).set_opt(Memory::SpearChargePosition, p.map(MemoryValue::Vec3));
            }
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.mob_nav_stop(me);
        sim.mob_stop_using_item(me);
        let b = sim.brain_mut(me);
        b.erase(Memory::SpearChargePosition);
        b.erase(Memory::SpearEngageTime);
        b.set(Memory::SpearStatus, MemoryValue::Int(SpearStatus::Retreat as i32));
    }
}

/// `SpearRetreat`: retreating, it runs to a point nine to eleven blocks from the target for up
/// to 100 ticks, then the status is cleared for another approach.
#[derive(Clone, Debug)]
pub struct SpearRetreat {
    pub speed: f64,
}

/// `new SpearRetreat(speedModifierWhenRepositioning)`: 100 ticks.
pub fn spear_retreat(speed: f64) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::SpearStatus, MemoryStatus::ValuePresent)];
    Behavior::new(SpearRetreat { speed }, entry, 100, 100).boxed()
}

impl Task for SpearRetreat {
    fn name(&self) -> &'static str {
        "SpearRetreat"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.spear_able_to_attack(me) else { return false };
        if sim.mob_is_using_item(me) {
            return false;
        }
        if sim.spear_status(me).unwrap_or(SpearStatus::Approach as i32) != SpearStatus::Retreat as i32 {
            return false;
        }
        let d = sim.dist_sqr_between(me, t).sqrt();
        let mount = if sim.entities[me].vehicle.is_some() { 2.0 } else { 0.0 };
        let tp = sim.entities[t].pos;
        let Some(away) = sim.spear_pos_away(me, (9.0 + mount - d).max(0.0), (11.0 + mount - d).max(1.0), tp) else {
            return false;
        };
        sim.brain_mut(me).set(Memory::SpearFleeingPosition, MemoryValue::Vec3(away));
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.mob_mut(me).aggressive = true;
        sim.brain_mut(me).set(Memory::SpearFleeingTime, MemoryValue::Int(0));
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).get_int(Memory::SpearFleeingTime).unwrap_or(100) < 100
            && sim.brain(me).has_memory(Memory::SpearFleeingPosition)
            && !sim.mob_nav_done(me)
            && sim.spear_able_to_attack(me).is_some()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let speed = sim.root_vehicle_charge_speed(me) as f64;
        sim.spear_look_at(me, t);
        let n = sim.brain(me).get_int(Memory::SpearFleeingTime).unwrap_or(0);
        sim.brain_mut(me).set(Memory::SpearFleeingTime, MemoryValue::Int(n + 1));
        if let Some(MemoryValue::Vec3(p)) = sim.brain(me).get(Memory::SpearFleeingPosition).cloned() {
            sim.mob_move_to(me, p, speed * self.speed);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.mob_nav_stop(me);
        sim.mob_mut(me).aggressive = false;
        sim.mob_stop_using_item(me);
        let b = sim.brain_mut(me);
        b.erase(Memory::SpearFleeingTime);
        b.erase(Memory::SpearFleeingPosition);
        b.erase(Memory::SpearStatus);
    }
}
