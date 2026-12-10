//! `Blaze`: a fiery monster that hovers at a height drawn every five seconds above its target,
//! falls slowly, is hurt by water, and fires volleys of three small fireballs after charging for
//! three seconds, or burns what comes within two blocks.

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    HurtByTargetGoal, LookAtPlayerGoal, MoveTowardsRestrictionGoal, NearestAttackableTargetGoal, RandomLookAroundGoal,
    RandomStrollGoal, StrollPosition,
};
use crate::mob::{EntityFilter, MobExt, MobKind};
use crate::path::PathType;
use std::any::Any;

/// `minecraft:blaze`.
#[derive(Debug)]
pub struct Blaze;

/// `Blaze`'s fields: `allowedHeightOffset`, `nextHeightOffsetChangeTick` and the charged flag.
#[derive(Clone, Debug)]
pub struct BlazeExt {
    pub allowed_height_offset: f32,
    pub next_height_offset_change_tick: i32,
    pub charged: bool,
}

impl MobExt for BlazeExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    /// `Blaze.isCharged` (which is also its `isOnFire`) of the blaze with id `uid`.
    pub fn blaze_charged(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<BlazeExt>(i).map(|b| b.charged)
    }

    fn blaze_set_charged(&mut self, i: usize, charged: bool) {
        if let Some(b) = self.mob_ext_mut::<BlazeExt>(i) {
            b.charged = charged;
        }
    }
}

impl MobKind for Blaze {
    /// `Blaze.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.goals.add(4, BlazeAttackGoal { attack_step: 0, attack_time: 0, last_seen: 0 });
        m.goals.add(5, MoveTowardsRestrictionGoal::new(1.0));
        // `new WaterAvoidingRandomStrollGoal(this, 1.0, 0.0F)`.
        m.goals.add(
            7,
            RandomStrollGoal { position: StrollPosition::WaterAvoiding { probability: 0.0 }, ..RandomStrollGoal::new(1.0) },
        );
        m.goals.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        m.goals.add(8, RandomLookAroundGoal::new());
        m.targets.add(1, HurtByTargetGoal::new(Vec::new()).set_alert_others(Vec::new()));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
    }

    /// `Blaze`'s constructor: water is out of bounds, lava costly, fire no matter.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::Water, -1.0);
        m.set_malus(PathType::Lava, 8.0);
        m.set_malus(PathType::FireInNeighbor, 0.0);
        m.set_malus(PathType::Fire, 0.0);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(BlazeExt { allowed_height_offset: 0.5, next_height_offset_change_tick: 0, charged: false }))
    }

    fn light_magic_value(&self) -> Option<f32> {
        Some(1.0)
    }

    fn sensitive_to_water(&self) -> bool {
        true
    }

    /// `Blaze.aiStep` before `super.aiStep()`: it falls at six tenths the speed. The burning
    /// sound and smoke draw only on clients.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        let e = &mut sim.entities[i];
        if !e.on_ground && e.vel[1] < 0.0 {
            e.vel[1] *= 0.6;
        }
    }

    /// `Blaze.customServerAiStep`: a new height to keep over its target every 100 ticks, and up
    /// it goes while the target's eyes are higher.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let Some(b) = sim.mob_ext_mut::<BlazeExt>(i) else { return };
        b.next_height_offset_change_tick -= 1;
        if b.next_height_offset_change_tick <= 0 {
            b.next_height_offset_change_tick = 100;
            // RANDOM: `(float)this.random.triangle(0.5, 6.891)`.
            let off = sim.entities[i].random.triangle(0.5, 6.891) as f32;
            if let Some(b) = sim.mob_ext_mut::<BlazeExt>(i) {
                b.allowed_height_offset = off;
            }
        }
        let off = sim.mob_ext::<BlazeExt>(i).map_or(0.5, |b| b.allowed_height_offset);
        if let Some(t) = sim.mob_target(i)
            && sim.eye_y(t) > sim.eye_y(i) + off as f64
            && sim.can_attack(i, t)
        {
            let vy = sim.entities[i].vel[1];
            sim.entities[i].vel[1] += (0.3f32 as f64 - vy) * 0.3f32 as f64;
        }
    }
}

/// `Blaze.BlazeAttackGoal`.
#[derive(Clone, Debug)]
pub struct BlazeAttackGoal {
    attack_step: i32,
    attack_time: i32,
    last_seen: i32,
}

impl Goal for BlazeAttackGoal {
    goal_basics!("BlazeAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        sim.is_alive(t) && sim.can_attack(me, t)
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.attack_step = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.blaze_set_charged(me, false);
        self.last_seen = 0;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.attack_time -= 1;
        let Some(t) = sim.mob_target(me) else { return };
        let seen = sim.mob_has_line_of_sight(me, t);
        if seen {
            self.last_seen = 0;
        } else {
            self.last_seen += 1;
        }
        let distance = sim.dist_sqr_between(me, t);
        let follow = sim.living(me).attributes.value("minecraft:follow_range");
        let tp = sim.entities[t].pos;
        if distance < 4.0 {
            if !seen {
                return;
            }
            if self.attack_time <= 0 {
                self.attack_time = 20;
                sim.mob_do_hurt_target(me, t);
            }
            sim.mob_mut(me).move_control.set_wanted_position(tp[0], tp[1], tp[2], 1.0);
        } else if distance < follow * follow && seen {
            let mp = sim.entities[me].pos;
            let xd = tp[0] - mp[0];
            let yd = (tp[1] + sim.entities[t].size().1 as f64 * 0.5) - (mp[1] + sim.entities[me].size().1 as f64 * 0.5);
            let zd = tp[2] - mp[2];
            if self.attack_time <= 0 {
                self.attack_step += 1;
                if self.attack_step == 1 {
                    self.attack_time = 60;
                    sim.blaze_set_charged(me, true);
                } else if self.attack_step <= 4 {
                    self.attack_time = 6;
                } else {
                    self.attack_time = 100;
                    self.attack_step = 0;
                    sim.blaze_set_charged(me, false);
                }
                if self.attack_step > 1 {
                    let sqd = distance.sqrt().sqrt() * 0.5;
                    // The shot's sound is level event 1018.
                    let r = &mut sim.entities[me].random;
                    // RANDOM: `this.blaze.getRandom().triangle(xd, 2.297 * sqd)`, then the same
                    // for zd.
                    let dx = r.triangle(xd, 2.297 * sqd);
                    let dz = r.triangle(zd, 2.297 * sqd);
                    let dir = crate::entity::normalize([dx, yd, dz]);
                    // `new SmallFireball(level, blaze, direction.normalize())` at the blaze,
                    // raised to `getY(0.5) + 0.5`.
                    let at = sim.entities[me].pos;
                    let j = sim.mob_shoot_fireball(me, at, dir, None);
                    let y = at[1] + sim.entities[me].size().1 as f64 * 0.5 + 0.5;
                    let to = [at[0], y, at[2]];
                    sim.set_entity_pos(j, to);
                    sim.entities[j].old_pos = to;
                }
            }
            sim.mob_look_at_entity_with(me, t, 10.0, 10.0);
        } else if self.last_seen < 5 {
            sim.mob_mut(me).move_control.set_wanted_position(tp[0], tp[1], tp[2], 1.0);
        }
    }
}
