//! `ChargeAttack`: an animal rushes its attack target at a fixed velocity, hurting and knocking
//! back the first living entity its box meets, then cools down.

use crate::Sim;
use crate::living::DamageSource;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, Task};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue};
use crate::mob::sensing::{EntityFilter, Targeting};
use crate::mob::util::{cos, sin};

/// `ChargeAttack`.
#[derive(Clone, Debug)]
pub struct ChargeAttack {
    pub time_between_attacks: i32,
    /// `chargeTargeting`.
    pub targeting: Targeting,
    pub speed: f32,
    pub knockback_force: f32,
    pub max_charge_distance: f64,
    pub max_target_detection_distance: f64,
    charge_velocity: [f64; 3],
    start_position: [f64; 3],
}

/// `new ChargeAttack(timeBetweenAttacks, chargeTargeting, speed, knockbackForce,
/// maxChargeDistance, maxTargetDetectionDistance, chargeSound)`: the sound draws nothing.
pub fn charge_attack(
    time_between_attacks: i32,
    targeting: Targeting,
    speed: f32,
    knockback_force: f32,
    max_charge_distance: f64,
    max_target_detection_distance: f64,
) -> Box<dyn BehaviorControl> {
    let entry =
        vec![(Memory::ChargeCooldownTicks, MemoryStatus::ValueAbsent), (Memory::AttackTarget, MemoryStatus::ValuePresent)];
    let t = ChargeAttack {
        time_between_attacks,
        targeting,
        speed,
        knockback_force,
        max_charge_distance,
        max_target_detection_distance,
        charge_velocity: [0.0; 3],
        start_position: [0.0; 3],
    };
    Behavior::with_default_duration(t, entry).boxed()
}

fn len_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

impl ChargeAttack {
    /// `dealKnockBack`: the charge speed (with the mob's speed and slowness) times the force,
    /// along the mob's yaw (`causeExtraKnockback`).
    fn deal_knockback(&self, sim: &mut Sim, me: usize, target: usize) {
        let level = |id: &str| sim.living(me).effect(id).map_or(0, |e| e.amplifier + 1);
        let boost = 0.25f32 * (level("minecraft:speed") - level("minecraft:slowness")) as f32;
        let speed = sim.living(me).attributes.value("minecraft:movement_speed") as f32;
        let factor = (self.speed * speed).clamp(0.2, 2.0) + boost;
        let knockback = factor * self.knockback_force;
        if knockback > 0.0 && sim.is_living(target) {
            let y = sim.living(me).y_rot * (std::f32::consts::PI / 180.0);
            let uid = sim.entities[me].uid;
            let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(uid), causing: Some(uid), at: None };
            let damage = sim.living(me).attributes.value("minecraft:attack_damage") as f32;
            let (xd, zd) = (sin(y as f64) as f64, -cos(y as f64) as f64);
            sim.living_knockback(target, knockback as f64, xd, zd, &src, damage, false);
            let v = &mut sim.entities[me].vel;
            v[0] *= 0.6;
            v[2] *= 0.6;
        }
    }
}

impl Task for ChargeAttack {
    fn name(&self) -> &'static str {
        "ChargeAttack"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.brain(me).has_memory(Memory::AttackTarget)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        if sim.entity_is_class(me, "TamableAnimal") && sim.is_tame(me) {
            return false;
        }
        let at = sim.entities[me].pos;
        if len_sqr(at, self.start_position) >= self.max_charge_distance * self.max_charge_distance {
            return false;
        }
        if len_sqr(sim.entities[t].pos, at) >= self.max_target_detection_distance * self.max_target_detection_distance {
            return false;
        }
        sim.has_line_of_sight(me, t) && !sim.brain(me).has_memory(Memory::ChargeCooldownTicks)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.start_position = sim.entities[me].pos;
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let (a, b) = (sim.entities[t].pos, sim.entities[me].pos);
        let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
        let s = self.speed as f64;
        self.charge_velocity = [n[0] * s, n[1] * s, n[2] * s];
        // The charge sound, if it can still charge, draws nothing.
        let _ = self.can_still_use(sim, me, time);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        sim.mob_turn_to(me, t, 360.0, 360.0);
        sim.entities[me].vel = self.charge_velocity;
        // `level.getEntities(LivingEntity, getBoundingBox(), chargeTargeting.test, list, 1)`.
        let area = sim.entities[me].aabb();
        let targeting = self.targeting;
        let hit = sim
            .living_in(&area, EntityFilter::Living)
            .into_iter()
            .find(|&j| sim.targeting_test(&targeting, Some(me), j));
        let Some(j) = hit else { return };
        let uid = sim.entities[j].uid;
        if sim.entities[me].passengers.contains(&uid) {
            return;
        }
        // `dealDamageToTarget`: `mobAttack` damage of the attack damage.
        let me_uid = sim.entities[me].uid;
        let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(me_uid), causing: Some(me_uid), at: None };
        let dmg = sim.living(me).attributes.value("minecraft:attack_damage") as f32;
        if sim.living_hurt(j, &src, dmg) {
            sim.ench_post_attack_effects(j, &src);
        }
        if let Some(j) = sim.index_of(uid) {
            self.deal_knockback(sim, me, j);
        }
        self.stop(sim, me, time);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.set(Memory::ChargeCooldownTicks, MemoryValue::Int(self.time_between_attacks));
        b.erase(Memory::AttackTarget);
    }
}
