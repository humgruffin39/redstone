//! `Ravager`: the raiders' beast, which tramples through leaves, bites, and roars after it has
//! been stunned.

use super::raider::{raider_finalize_spawn, raider_ai_step, raider_hurt, raider_loot_data, raider_pick_up_item,
    raider_removes_when_far_away, raider_requires_custom_persistence, register_raider_goals};
use crate::Sim;
use crate::entity::{Aabb, EntityKind};
use crate::living::DamageSource;
use crate::mob::goals::{
    FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal, RandomStrollGoal,
};
use crate::mob::sensing::inflate;
use crate::mob::{EntityFilter, Flags, MobExt, MobKind, SpawnReason};
use crate::path::PathType;
use crate::vibration::GameEvent;
use rdk_core::Pos;

/// `minecraft:ravager`.
#[derive(Debug)]
pub struct Ravager;

impl Sim {
    /// `Ravager.blockedByItem`: a shield's block stuns an unroaring ravager for 40 ticks half
    /// the time, else knocks the defender back hard.
    pub fn ravager_blocked_by_item(&mut self, uid: u64, defender: u64) {
        let (Some(i), Some(d)) = (self.index_of(uid), self.index_of(defender)) else { return };
        if self.raider(i).is_none_or(|r| r.roar_tick != 0) {
            return;
        }
        // RANDOM: `this.random.nextDouble() < 0.5`.
        if self.entities[i].random.next_double() < 0.5 {
            if let Some(r) = self.raider_mut(i) {
                r.stunned_tick = 40;
            }
            // `defender.push(this)`.
            self.entity_push(d, i);
        } else {
            strong_knockback(self, i, d);
        }
    }

    /// The ravager's `attackTick`, `stunnedTick` and `roarTick`.
    pub fn ravager_ticks(&self, uid: u64) -> Option<(i32, i32, i32)> {
        let r = self.raider_by_id(uid)?;
        Some((r.attack_tick, r.stunned_tick, r.roar_tick))
    }
}

/// `Ravager.strongKnockback`: `entity.push` away from the ravager, four over the squared
/// distance across, and a fifth of a block up.
fn strong_knockback(sim: &mut Sim, i: usize, j: usize) {
    let (a, b) = (sim.entities[i].pos, sim.entities[j].pos);
    let xd = b[0] - a[0];
    let zd = b[2] - a[2];
    let dd = (xd * xd + zd * zd).max(0.001);
    let v = &mut sim.entities[j].vel;
    v[0] += xd / dd * 4.0;
    v[1] += 0.2;
    v[2] += zd / dd * 4.0;
}

/// `Ravager.roar`: the living within 4 (bar ravagers, and armor stands without mob griefing)
/// take 6 attack damage unless they are illagers, and all but players are knocked away.
fn roar(sim: &mut Sim, i: usize) {
    if !sim.is_alive(i) {
        return;
    }
    let griefing = sim.rule_on("mob_griefing", true);
    let area = inflate(&sim.entities[i].aabb(), 4.0, 4.0, 4.0);
    let mut found = sim.living_in(&area, EntityFilter::Living);
    found.retain(|&j| {
        let id = &sim.living(j).id;
        id != "minecraft:ravager" && sim.is_alive(j) && (griefing || id != "minecraft:armor_stand")
    });
    let uid = sim.entities[i].uid;
    for j in found {
        if !sim.entity_is_class(j, "AbstractIllager") {
            sim.hurt_from(j, "minecraft:mob_attack", 6.0, Some(uid), Some(uid));
        }
        if !sim.is_player(j) {
            strong_knockback(sim, i, j);
        }
    }
    sim.entity_event(i, GameEvent::EntityAction, None);
}

impl MobKind for Ravager {
    /// `Ravager.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        register_raider_goals(sim, i);
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(4, MeleeAttackGoal::new(1.0, true));
        m.goals.add(5, RandomStrollGoal::water_avoiding(0.4));
        m.goals.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 8.0));
        m.targets.add(2, HurtByTargetGoal::new(vec!["Raider"]).set_alert_others(Vec::new()));
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
        let not_baby: crate::mob::sensing::TargetSelector = |sim, _, j| !sim.living(j).is_baby();
        m.targets.add(
            4,
            NearestAttackableTargetGoal::with(EntityFilter::Class("AbstractVillager"), 10, true, false, Some(not_baby)),
        );
        m.targets.add(4, NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:iron_golem"), true));
    }

    /// The constructor: leaves cost nothing to path through.
    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.mob_mut(i).set_malus(PathType::Leaves, 0.0);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        super::raider::new_raider_ext()
    }

    /// `Raider.finalizeSpawn`: a ravager never leads (`canBeLeader` is false).
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        raider_finalize_spawn(sim, i, reason, false);
    }

    /// `Ravager.updateControlFlags`, which `Mob.tick` calls every fifth tick: a raider riding it
    /// does not take its controls, and the `TARGET` flag follows too.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !sim.entities[i].ticks.is_multiple_of(5) {
            return;
        }
        let first = sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u));
        let no_controller = !first.is_some_and(|j| sim.is_mob(j))
            || first.is_some_and(|j| crate::living::type_in_tag(&sim.living(j).id, "minecraft:raiders"));
        let in_boat = sim.entities[i]
            .vehicle
            .and_then(|u| sim.index_of(u))
            .is_some_and(|v| matches!(sim.entities[v].kind, EntityKind::Boat(_)));
        let g = &mut sim.mob_mut(i).goals;
        g.set_control_flag(Flags::MOVE, no_controller);
        g.set_control_flag(Flags::JUMP, no_controller && !in_boat);
        g.set_control_flag(Flags::LOOK, no_controller);
        g.set_control_flag(Flags::TARGET, no_controller);
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        raider_ai_step(sim, i);
    }

    /// `Ravager.aiStep` after `Mob`'s: its speed eases toward 0.3 (0.35 with a target), it
    /// tramples leaves it bumps into (or jumps), and its attack, stun and roar times run down.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        if !sim.is_alive(i) {
            return;
        }
        const SPEED: &str = "minecraft:movement_speed";
        if self.is_immobile(sim, i) {
            sim.living_mut(i).attributes.set_base(SPEED, 0.0);
        } else {
            let max = if sim.mob(i).target.is_some() { 0.35 } else { 0.3 };
            let base = sim.living(i).attributes.base(SPEED);
            sim.living_mut(i).attributes.set_base(SPEED, base + 0.1 * (max - base));
        }
        if sim.entities[i].horizontal_collision && sim.rule_on("mob_griefing", true) {
            let mut destroyed = false;
            let bb: Aabb = inflate(&sim.entities[i].aabb(), 0.2, 0.2, 0.2);
            let uid = sim.entities[i].uid;
            for x in bb[0].floor() as i32..=bb[3].floor() as i32 {
                for y in bb[1].floor() as i32..=bb[4].floor() as i32 {
                    for z in bb[2].floor() as i32..=bb[5].floor() as i32 {
                        let p = Pos::new(x, y, z);
                        let s = sim.get(p);
                        if sim.p.info(s).is_a("LeavesBlock") {
                            let src = Some(crate::vibration::Source::Entity(uid));
                            destroyed = sim.destroy_block_by(p, true, src, 512) || destroyed;
                        }
                    }
                }
            }
            if !destroyed && sim.entities[i].on_ground {
                sim.jump_from_ground(i);
            }
        }
        let Some(r) = sim.raider_mut(i) else { return };
        let mut roar_now = false;
        if r.roar_tick > 0 {
            r.roar_tick -= 1;
            roar_now = r.roar_tick == 10;
        }
        if roar_now {
            roar(sim, i);
        }
        let Some(r) = sim.raider_mut(i) else { return };
        if r.attack_tick > 0 {
            r.attack_tick -= 1;
        }
        if r.stunned_tick > 0 {
            r.stunned_tick -= 1;
            let done = r.stunned_tick == 0;
            // `stunEffect`.
            // RANDOM: `this.random.nextInt(6) == 0`, then two `nextDouble()` for the particle.
            if sim.entities[i].random.next_int(6) == 0 {
                sim.entities[i].random.next_double();
                sim.entities[i].random.next_double();
            }
            if done && let Some(r) = sim.raider_mut(i) {
                r.roar_tick = 20;
            }
        }
    }

    /// `Ravager.isImmobile`: dead or dying, or while attacking, stunned or roaring.
    fn is_immobile(&self, sim: &Sim, i: usize) -> bool {
        sim.living(i).dead_or_dying()
            || sim.raider(i).is_some_and(|r| r.attack_tick > 0 || r.stunned_tick > 0 || r.roar_tick > 0)
    }

    /// `Ravager.hasLineOfSight`: blind while stunned or roaring.
    fn has_line_of_sight(&self, sim: &Sim, i: usize, target: usize) -> bool {
        let dazed = sim.raider(i).is_some_and(|r| r.stunned_tick > 0 || r.roar_tick > 0);
        !dazed && sim.has_line_of_sight(i, target)
    }

    /// `Ravager.doHurtTarget`: 10 ticks of the attack, then `Mob`'s.
    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        if let Some(r) = sim.raider_mut(i) {
            r.attack_tick = 10;
        }
        sim.mob_do_hurt_target_default(i, target)
    }

    /// `Ravager.getAttackBoundingBox`: `Mob`'s, 0.05 narrower each side.
    fn attack_bounding_box(&self, _sim: &Sim, _i: usize, b: Aabb) -> Aabb {
        [b[0] + 0.05, b[1], b[2] + 0.05, b[3] - 0.05, b[4], b[5] - 0.05]
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        45.0
    }

    /// `Raider.die`, before `LivingEntity`'s.
    fn died(&self, sim: &mut Sim, i: usize, src: &DamageSource) {
        sim.raid_raider_died(i, src.causing);
    }

    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        raider_requires_custom_persistence(sim, i)
    }

    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        raider_pick_up_item(sim, i, item);
    }

    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        raider_loot_data(sim, i)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, dist_sqr: f64) -> bool {
        raider_removes_when_far_away(sim, i, dist_sqr)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        raider_hurt(sim, i, src, amount)
    }
}
