//! `Guardian` and `ElderGuardian`: water monsters that swim by their own move control, flop
//! about on land, prick what hits them while they keep still, and lock a beam on a player,
//! squid or axolotl more than three blocks off: after `getAttackDuration` ticks (80, or 60 for
//! an elder) of seeing it, magic damage and a melee hit. An elder also gives mining fatigue to
//! players within 50 blocks every minute.

use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, EffectInstance};
use crate::mob::control::{MoveKind, Operation, rotlerp};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    LookAtPlayerGoal, MoveTowardsRestrictionGoal, NearestAttackableTargetGoal, RandomLookAroundGoal, RandomStrollGoal,
};
use crate::mob::util::atan2;
use crate::mob::{EntityFilter, MobExt, MobKind};
use crate::path::NavKind;
use crate::path::PathType;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:guardian`.
#[derive(Debug)]
pub struct Guardian;

/// `minecraft:elder_guardian`.
#[derive(Debug)]
pub struct ElderGuardian;

/// A guardian's `DATA_ID_MOVING` and `DATA_ID_ATTACK_TARGET`, and a `randomStrollGoal.trigger()`
/// waiting for the stroll goal (which is out of reach while its selector runs).
#[derive(Clone, Debug)]
pub struct GuardianExt {
    pub moving: bool,
    pub active_target: Option<u64>,
    pub stroll_trigger: bool,
}

impl MobExt for GuardianExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    fn guardian(&self, i: usize) -> &GuardianExt {
        self.mob_ext::<GuardianExt>(i).expect("a guardian")
    }

    fn guardian_mut(&mut self, i: usize) -> &mut GuardianExt {
        self.mob_ext_mut::<GuardianExt>(i).expect("a guardian")
    }

    /// `Guardian.hasActiveAttackTarget`, as the id of the entity its beam is on, of the guardian
    /// with id `uid`.
    pub fn guardian_beam_target(&self, uid: u64) -> Option<u64> {
        let i = self.index_of(uid)?;
        self.mob_ext::<GuardianExt>(i).and_then(|g| g.active_target)
    }

    /// `Guardian.isMoving` of the guardian with id `uid`.
    pub fn guardian_moving(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<GuardianExt>(i).map(|g| g.moving)
    }

    /// `randomStrollGoal.trigger()`.
    fn guardian_trigger_stroll(&mut self, i: usize) {
        self.guardian_mut(i).stroll_trigger = true;
    }

    /// `GuardianMoveControl.tick`: turns and drifts toward the wanted point with a wobble, and
    /// looks a little ahead.
    fn guardian_move_tick(&mut self, i: usize) {
        let mc = self.mob(i).move_control.clone();
        if mc.operation == Operation::MoveTo && !self.mob_nav_done(i) {
            let p = self.entities[i].pos;
            let delta = [mc.wanted[0] - p[0], mc.wanted[1] - p[1], mc.wanted[2] - p[2]];
            let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
            let (xd, yd, zd) = (delta[0] / length, delta[1] / length, delta[2] / length);
            let y_rot_d = (atan2(delta[2], delta[0]) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32 - 90.0;
            let speed_attr = self.living(i).attributes.value("minecraft:movement_speed");
            let l = self.living_mut(i);
            l.y_rot = rotlerp(l.y_rot, y_rot_d, 90.0);
            l.y_body_rot = l.y_rot;
            let target_speed = (mc.speed_modifier * speed_attr) as f32;
            let new_speed = l.speed + 0.125 * (target_speed - l.speed);
            let y_rot = l.y_rot;
            self.mob_set_speed(i, new_speed);
            let id_tick = (self.entities[i].ticks as i32).wrapping_add(self.entities[i].uid as i32);
            let push = (id_tick as f64 * 0.5).sin() * 0.05;
            let cos = ((y_rot * (std::f64::consts::PI / 180.0) as f32) as f64).cos();
            let sin = ((y_rot * (std::f64::consts::PI / 180.0) as f32) as f64).sin();
            let y_push = (id_tick as f64 * 0.75).sin() * 0.05;
            let v = &mut self.entities[i].vel;
            v[0] += push * cos;
            v[1] += y_push * (sin + cos) * 0.25 + new_speed as f64 * yd * 0.1;
            v[2] += push * sin;
            let new_look = [p[0] + xd * 2.0, self.eye_y(i) + yd / length, p[2] + zd * 2.0];
            let look = &self.mob(i).look;
            let old = if look.is_looking_at_target() { look.wanted } else { new_look };
            let lerp = |a: f64, b: f64| a + 0.125 * (b - a);
            let at = [lerp(old[0], new_look[0]), lerp(old[1], new_look[1]), lerp(old[2], new_look[2])];
            self.mob_mut(i).look.set_look_at(at, 10.0, 40.0);
            self.guardian_mut(i).moving = true;
        } else {
            self.mob_set_speed(i, 0.0);
            self.guardian_mut(i).moving = false;
        }
    }
}

/// `GuardianAttackSelector`: players, squids and axolotls more than three blocks away.
fn guardian_attack_selector(sim: &Sim, me: Option<usize>, t: usize) -> bool {
    let kind = sim.entity_is_class(t, "Player") || sim.entity_is_class(t, "Squid") || sim.entity_is_class(t, "Axolotl");
    kind && me.is_some_and(|m| sim.dist_sqr_between(t, m) > 9.0)
}

macro_rules! guardian_kind {
    ($kind:ident, $elder:expr) => {
        impl MobKind for $kind {
            /// `Guardian.registerGoals` (an elder's stroll waits 400 ticks, set by its
            /// constructor).
            fn register_goals(&self, sim: &mut Sim, i: usize) {
                let m = sim.mob_mut(i);
                m.goals.add(4, GuardianAttackGoal { attack_time: 0, elder: $elder });
                m.goals.add(5, WithFlags { inner: MoveTowardsRestrictionGoal::new(1.0), flags: Flags::MOVE | Flags::LOOK });
                m.goals.add(7, GuardianStrollGoal(RandomStrollGoal::with(1.0, if $elder { 400 } else { 80 }, true)));
                m.goals.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
                m.goals.add(8, LookAtPlayerGoal::with(EntityFilter::Class("Guardian"), 12.0, 0.01, false));
                m.goals.add(9, RandomLookAroundGoal::new());
                m.targets.add(
                    1,
                    NearestAttackableTargetGoal::with(EntityFilter::Living, 10, true, false, Some(guardian_attack_selector)),
                );
            }

            /// `Guardian`'s constructor: water costs nothing, and the tail's starting point is
            /// drawn; an elder is also persistent.
            fn construct(&self, sim: &mut Sim, i: usize) {
                sim.mob_mut(i).set_malus(PathType::Water, 0.0);
                // RANDOM: `this.clientSideTailAnimation = this.random.nextFloat()`.
                sim.entities[i].random.next_float();
                if $elder {
                    sim.mob_mut(i).persistent = true;
                }
            }

            fn new_ext(&self) -> Option<Box<dyn MobExt>> {
                Some(Box::new(GuardianExt { moving: false, active_target: None, stroll_trigger: false }))
            }

            fn nav_kind(&self) -> NavKind {
                NavKind::WaterBound { allow_breaching: false }
            }

            fn move_kind(&self) -> MoveKind {
                MoveKind::Custom
            }

            fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
                sim.guardian_move_tick(i);
            }

            fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
                160
            }

            fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
                180.0
            }

            /// `MovementEmission.EVENTS`: game events but no sounds, so no pitch draws.
            fn movement_emission(&self) -> (bool, bool) {
                (false, true)
            }

            /// `Guardian.getWalkTargetValue`: water is worth 10 plus its light.
            fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
                if sim.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water) {
                    10.0 + sim.pathfinding_cost_from_light(pos)
                } else {
                    sim.default_walk_target_value(i, pos)
                }
            }

            /// `Guardian.aiStep` before `super.aiStep()`: breath in water, flopping on land, and
            /// facing the beam's target. The rest is the client's.
            fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
                if !(sim.entities[i].alive && sim.living(i).health > 0.0) {
                    return;
                }
                if sim.is_in_water(i) {
                    sim.living_mut(i).air = 300;
                } else if sim.entities[i].on_ground {
                    let r = &mut sim.entities[i].random;
                    // RANDOM: `(this.random.nextFloat() * 2.0F - 1.0F) * 0.4F` for x, then for z.
                    let x = (r.next_float() * 2.0 - 1.0) * 0.4;
                    let z = (r.next_float() * 2.0 - 1.0) * 0.4;
                    // RANDOM: `this.setYRot(this.random.nextFloat() * 360.0F)`.
                    let y_rot = r.next_float() * 360.0;
                    let v = &mut sim.entities[i].vel;
                    v[0] += x as f64;
                    v[1] += 0.5;
                    v[2] += z as f64;
                    sim.living_mut(i).y_rot = y_rot;
                    sim.entities[i].on_ground = false;
                }
                if sim.guardian(i).active_target.is_some() {
                    let l = sim.living_mut(i);
                    l.y_rot = l.y_head_rot;
                }
            }

            /// `Guardian.hurtServer`: two thorns damage back at a living attacker while it keeps
            /// still, and off it strolls.
            fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
                let direct = src.direct.and_then(|u| sim.index_of(u)).filter(|&j| sim.is_living(j));
                if !sim.guardian(i).moving
                    && !src.is("minecraft:avoids_guardian_thorns")
                    && src.kind != "minecraft:thorns"
                    && let Some(j) = direct
                {
                    let me = sim.entities[i].uid;
                    let thorns = DamageSource { kind: "minecraft:thorns", direct: Some(me), causing: Some(me), at: None };
                    sim.living_hurt(j, &thorns, 2.0);
                }
                sim.guardian_trigger_stroll(i);
                sim.living_hurt_server(i, src, amount)
            }

            /// `Guardian.travelInWater`.
            fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
                sim.move_relative(i, 0.1, input);
                let v = sim.entities[i].vel;
                sim.entity_move(i, v);
                let v = &mut sim.entities[i].vel;
                v[0] *= 0.9;
                v[1] *= 0.9;
                v[2] *= 0.9;
                if !sim.guardian(i).moving && sim.mob(i).target.is_none() {
                    sim.entities[i].vel[1] += -0.005;
                }
                true
            }

            /// `ElderGuardian.customServerAiStep`: mining fatigue around it every 1200 ticks, and
            /// a home where it is.
            fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
                if !$elder {
                    return;
                }
                let id_tick = (sim.entities[i].ticks as i32).wrapping_add(sim.entities[i].uid as i32);
                if id_tick % 1200 == 0 {
                    elder_mining_fatigue(sim, i);
                }
                if !sim.mob(i).has_home() {
                    let at = sim.entities[i].block_pos();
                    sim.mob_mut(i).restrict_to(at, 16);
                }
            }
        }
    };
}

guardian_kind!(Guardian, false);
guardian_kind!(ElderGuardian, true);

/// `MobEffectUtil.addEffectToPlayersAround(level, elder, position, 50.0, MINING_FATIGUE 6000 x2,
/// 1200)`: survival players within 50 blocks without as strong an effect lasting past a minute.
/// Teams are not modelled, so no player is the elder's ally.
fn elder_mining_fatigue(sim: &mut Sim, i: usize) {
    let at = sim.entities[i].pos;
    for j in sim.player_indices() {
        if sim.is_creative(j) || sim.is_spectator(j) {
            continue;
        }
        let p = sim.entities[j].pos;
        let d = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
        if d >= 50.0 * 50.0 {
            continue;
        }
        let ok = match sim.living(j).effect("minecraft:mining_fatigue") {
            None => true,
            Some(e) => e.amplifier < 2 || e.duration != -1 && e.duration <= 1199,
        };
        if ok {
            sim.living_add_effect(j, EffectInstance::new("minecraft:mining_fatigue", 6000, 2));
        }
    }
}

/// A goal with the flags `setFlags` gave it in place of its own.
#[derive(Clone, Debug)]
pub struct WithFlags<G: Goal + Clone> {
    pub inner: G,
    pub flags: Flags,
}

impl<G: Goal + Clone> Goal for WithFlags<G> {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn flags(&self) -> Flags {
        self.flags
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.inner.can_use(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.inner.can_continue_to_use(sim, me)
    }
    fn is_interruptable(&self) -> bool {
        self.inner.is_interruptable()
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.inner.start(sim, me)
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.inner.stop(sim, me)
    }
    fn requires_update_every_tick(&self) -> bool {
        self.inner.requires_update_every_tick()
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.inner.tick(sim, me)
    }
}

/// The guardian's `RandomStrollGoal(this, 1.0, 80)` with `setFlags(MOVE, LOOK)`; a waiting
/// `trigger()` is passed on before it asks whether it can run, the only place it reads it.
#[derive(Clone, Debug)]
pub struct GuardianStrollGoal(pub RandomStrollGoal);

impl Goal for GuardianStrollGoal {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if std::mem::take(&mut sim.guardian_mut(me).stroll_trigger) {
            self.0.trigger();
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
}

/// `Guardian.GuardianAttackGoal`: the beam.
#[derive(Clone, Debug)]
pub struct GuardianAttackGoal {
    attack_time: i32,
    elder: bool,
}

impl GuardianAttackGoal {
    fn attack_duration(&self) -> i32 {
        if self.elder { 60 } else { 80 }
    }
}

impl Goal for GuardianAttackGoal {
    goal_basics!("GuardianAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_some_and(|t| sim.is_alive(t))
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_use(sim, me) && (self.elder || sim.mob_target(me).is_some_and(|t| sim.dist_sqr_between(me, t) > 9.0))
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.attack_time = -10;
        sim.mob_nav_stop(me);
        if let Some(t) = sim.mob_target(me) {
            sim.mob_look_at_entity_with(me, t, 90.0, 90.0);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.guardian_mut(me).active_target = None;
        sim.mob_set_target(me, None);
        sim.guardian_trigger_stroll(me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        sim.mob_nav_stop(me);
        sim.mob_look_at_entity_with(me, t, 90.0, 90.0);
        if !sim.has_line_of_sight(me, t) {
            sim.mob_set_target(me, None);
            return;
        }
        self.attack_time += 1;
        if self.attack_time == 0 {
            // Entity event 21 starts the beam's sound on clients.
            let uid = sim.entities[t].uid;
            sim.guardian_mut(me).active_target = Some(uid);
        } else if self.attack_time >= self.attack_duration() {
            let mut magic = 1.0;
            if sim.difficulty_id() == 3 {
                magic += 2.0;
            }
            if self.elder {
                magic += 2.0;
            }
            let uid = sim.entities[me].uid;
            let src = DamageSource { kind: "minecraft:indirect_magic", direct: Some(uid), causing: Some(uid), at: None };
            sim.living_hurt(t, &src, magic);
            sim.mob_do_hurt_target(me, t);
            sim.mob_set_target(me, None);
        }
    }
}
