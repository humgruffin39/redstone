//! `Squid` and `GlowSquid`: water creatures that push themselves along by a drawn movement
//! vector each stroke of their tentacles, flee what hurt them, squirt ink when hurt (thirty
//! particles, each with three draws), and choke out of water.

use crate::Sim;
use crate::goal_basics;
use crate::living::DamageSource;
use crate::mob::goal::{Flags, Goal};
use crate::mob::util::{atan2, cos, reduced_tick_delay, sin};
use crate::mob::{MobExt, MobKind};
use std::any::Any;
use std::f32::consts::PI;

/// `minecraft:squid`.
#[derive(Debug)]
pub struct Squid;

/// `minecraft:glow_squid`.
#[derive(Debug)]
pub struct GlowSquid;

/// A squid's fields: its tentacles' stroke, its swimming vector and its body's tilt, and a glow
/// squid's `DATA_DARK_TICKS_REMAINING`.
#[derive(Clone, Debug)]
pub struct SquidExt {
    pub x_body_rot: f32,
    pub z_body_rot: f32,
    pub tentacle_movement: f32,
    pub tentacle_speed: f32,
    pub rotate_speed: f32,
    pub movement_vector: [f64; 3],
    pub dark_ticks: i32,
}

impl MobExt for SquidExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    fn squid(&self, i: usize) -> &SquidExt {
        self.mob_ext::<SquidExt>(i).expect("a squid")
    }

    fn squid_mut(&mut self, i: usize) -> &mut SquidExt {
        self.mob_ext_mut::<SquidExt>(i).expect("a squid")
    }

    /// The squid with id `uid`'s movement vector.
    pub fn squid_movement_vector(&self, uid: u64) -> Option<[f64; 3]> {
        let i = self.index_of(uid)?;
        self.mob_ext::<SquidExt>(i).map(|s| s.movement_vector)
    }

    /// `GlowSquid.getDarkTicksRemaining` of the glow squid with id `uid`.
    pub fn glow_squid_dark_ticks(&self, uid: u64) -> Option<i32> {
        let i = self.index_of(uid)?;
        self.mob_ext::<SquidExt>(i).map(|s| s.dark_ticks)
    }

    /// `1.0F / (random.nextFloat() + 1.0F) * 0.2F`.
    fn squid_draw_tentacle_speed(&mut self, i: usize) -> f32 {
        // RANDOM: `1.0F / (this.random.nextFloat() + 1.0F) * 0.2F`.
        1.0 / (self.entities[i].random.next_float() + 1.0) * 0.2
    }

    /// `Squid.aiStep` after `super.aiStep()`.
    fn squid_ai_step(&mut self, i: usize) {
        let s = self.squid_mut(i);
        s.tentacle_movement += s.tentacle_speed;
        if s.tentacle_movement as f64 > std::f64::consts::PI * 2.0 {
            s.tentacle_movement -= (std::f64::consts::PI * 2.0) as f32;
            // RANDOM: `this.random.nextInt(10) == 0`.
            if self.entities[i].random.next_int(10) == 0 {
                let speed = self.squid_draw_tentacle_speed(i);
                self.squid_mut(i).tentacle_speed = speed;
            }
            // Entity event 19 resets the clients' stroke.
        }
        if self.is_in_water(i) {
            let s = self.squid(i).clone();
            if s.tentacle_movement < PI {
                let scale = s.tentacle_movement / PI;
                if scale as f64 > 0.75 {
                    self.entities[i].vel = s.movement_vector;
                    self.squid_mut(i).rotate_speed = 1.0;
                } else {
                    self.squid_mut(i).rotate_speed *= 0.8;
                }
            } else {
                let v = &mut self.entities[i].vel;
                v[0] *= 0.9;
                v[1] *= 0.9;
                v[2] *= 0.9;
                self.squid_mut(i).rotate_speed *= 0.99;
            }
            let v = self.entities[i].vel;
            let horizontal = (v[0] * v[0] + v[2] * v[2]).sqrt();
            let l = self.living_mut(i);
            l.y_body_rot += (-(atan2(v[0], v[2]) as f32) * (180.0 / PI) - l.y_body_rot) * 0.1;
            l.y_rot = l.y_body_rot;
            let s = self.squid_mut(i);
            s.z_body_rot += PI * s.rotate_speed * 1.5;
            s.x_body_rot += (-(atan2(horizontal, v[1]) as f32) * (180.0 / PI) - s.x_body_rot) * 0.1;
        } else {
            let mut yd = self.entities[i].vel[1];
            if let Some(e) = self.living(i).effect("minecraft:levitation") {
                yd = 0.05 * (e.amplifier + 1) as f64;
            } else {
                // `getGravity`: `getDefaultGravity` is 0.08 unless it has no gravity.
                yd -= if self.living(i).no_gravity { 0.0 } else { 0.08 };
            }
            let drag = self.air_drag(i);
            self.entities[i].vel = [0.0, yd * drag, 0.0];
            let s = self.squid_mut(i);
            s.x_body_rot += (-90.0 - s.x_body_rot) * 0.02;
        }
    }

    /// `Squid.spawnInk`: the squirt's pitch, then thirty ink particles' directions and spreads.
    fn squid_spawn_ink(&mut self, i: usize) {
        // RANDOM: `makeSound(getSquirtSound())`: `getVoicePitch()`.
        self.voice_pitch(i);
        let r = &mut self.entities[i].random;
        for _ in 0..30 {
            // RANDOM: `this.random.nextFloat() * 0.6 - 0.3` for x, then for z, then
            // `inkPosOffsetScale + this.random.nextFloat() * 2.0F`.
            r.next_float();
            r.next_float();
            r.next_float();
        }
    }
}

/// `AgeableWaterCreature.handleAirSupply`: out of water it runs out of breath, then chokes.
fn handle_air_supply(sim: &mut Sim, i: usize, air_before: i32) {
    if sim.entities[i].alive && sim.living(i).health > 0.0 && !sim.is_in_water(i) {
        sim.living_mut(i).air = air_before - 1;
        if sim.living(i).air <= -20 {
            sim.living_mut(i).air = 0;
            sim.living_hurt(i, &DamageSource::of("minecraft:drown"), 2.0);
        }
    } else {
        sim.living_mut(i).air = 300;
    }
}

macro_rules! squid_kind {
    ($kind:ident, $glow:expr) => {
        impl MobKind for $kind {
            /// `Squid.registerGoals`.
            fn register_goals(&self, sim: &mut Sim, i: usize) {
                let m = sim.mob_mut(i);
                m.goals.add(0, SquidRandomMovementGoal);
                m.goals.add(1, SquidFleeGoal { flee_ticks: 0 });
            }

            /// `AgeableWaterCreature`'s constructor (water costs nothing) and `Squid`'s, which
            /// draws the tentacles' speed.
            fn construct(&self, sim: &mut Sim, i: usize) {
                sim.mob_mut(i).set_malus(crate::path::PathType::Water, 0.0);
                let speed = sim.squid_draw_tentacle_speed(i);
                sim.squid_mut(i).tentacle_speed = speed;
            }

            fn new_ext(&self) -> Option<Box<dyn MobExt>> {
                Some(Box::new(SquidExt {
                    x_body_rot: 0.0,
                    z_body_rot: 0.0,
                    tentacle_movement: 0.0,
                    tentacle_speed: 0.0,
                    rotate_speed: 0.0,
                    movement_vector: [0.0; 3],
                    dark_ticks: 0,
                }))
            }

            /// `AgeableWaterCreature.getAmbientSoundInterval`.
            fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
                120
            }

            /// `Squid.BABY_DIMENSIONS`.
            fn baby_dims(&self) -> Option<(f32, f32, f32)> {
                Some((0.5, 0.5, 0.37))
            }

            fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
                false
            }

            /// `MovementEmission.EVENTS`: game events but no sounds, so no pitch draws.
            fn movement_emission(&self) -> (bool, bool) {
                (false, true)
            }

            fn base_tick_post(&self, sim: &mut Sim, i: usize, air_before: i32) {
                handle_air_supply(sim, i, air_before);
            }

            /// `Squid.travel`: it only moves by its velocity.
            fn travel(&self, sim: &mut Sim, i: usize, _input: [f64; 3]) -> bool {
                let v = sim.entities[i].vel;
                sim.entity_move(i, v);
                true
            }

            /// `Squid.aiStep` (and `GlowSquid.aiStep`) after `super.aiStep()`.
            fn ai_step_post(&self, sim: &mut Sim, i: usize) {
                sim.squid_ai_step(i);
                if $glow {
                    let s = sim.squid_mut(i);
                    if s.dark_ticks > 0 {
                        s.dark_ticks -= 1;
                    }
                    // `addParticle(GLOW, getRandomX(0.6), getRandomY(), getRandomZ(0.6), ...)`:
                    // the server draws the arguments.
                    let r = &mut sim.entities[i].random;
                    // RANDOM: `getRandomX(0.6)`: `random.nextDouble()`; `getRandomY()`:
                    // `random.nextDouble()`; `getRandomZ(0.6)`: `random.nextDouble()`.
                    r.next_double();
                    r.next_double();
                    r.next_double();
                }
            }

            /// `Squid.hurtServer` (and `GlowSquid`'s, which darkens first): ink when a mob hurt
            /// it.
            fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
                let hurt = if sim.living_hurt_server(i, src, amount) && sim.living(i).last_hurt_by_mob.is_some() {
                    sim.squid_spawn_ink(i);
                    true
                } else {
                    false
                };
                if $glow && hurt {
                    sim.squid_mut(i).dark_ticks = 100;
                }
                hurt
            }
        }
    };
}

squid_kind!(Squid, false);
squid_kind!(GlowSquid, true);

/// `Squid.SquidRandomMovementGoal`: a new direction now and then, or none when it has idled.
#[derive(Clone, Debug)]
pub struct SquidRandomMovementGoal;

impl Goal for SquidRandomMovementGoal {
    goal_basics!("SquidRandomMovementGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.living(me).no_action_time > 100 {
            sim.squid_mut(me).movement_vector = [0.0; 3];
            return;
        }
        // RANDOM: `this.squid.getRandom().nextInt(reducedTickDelay(50)) == 0`, drawn first.
        let pick = sim.entities[me].random.next_int(reduced_tick_delay(50)) == 0;
        let has = {
            let v = sim.squid(me).movement_vector;
            v[0] * v[0] + v[1] * v[1] + v[2] * v[2] > 1.0e-5f32 as f64
        };
        if pick || !sim.entities[me].was_touching_water || !has {
            let r = &mut sim.entities[me].random;
            // RANDOM: `this.squid.getRandom().nextFloat() * (float) (Math.PI * 2)`.
            let angle = r.next_float() * (std::f64::consts::PI * 2.0) as f32;
            // RANDOM: `-0.1F + this.squid.getRandom().nextFloat() * 0.2F`.
            let y = -0.1f32 + r.next_float() * 0.2;
            let v = [(cos(angle as f64) * 0.2) as f64, y as f64, (sin(angle as f64) * 0.2) as f64];
            sim.squid_mut(me).movement_vector = v;
        }
    }
}

/// `Squid.SquidFleeGoal`: in water, away from what hurt it within ten blocks.
#[derive(Clone, Debug)]
pub struct SquidFleeGoal {
    flee_ticks: i32,
}

impl SquidFleeGoal {
    fn attacker(sim: &Sim, me: usize) -> Option<usize> {
        sim.living(me).last_hurt_by_mob.and_then(|u| sim.index_of(u))
    }
}

impl Goal for SquidFleeGoal {
    goal_basics!("SquidFleeGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(a) = SquidFleeGoal::attacker(sim, me) else { return false };
        sim.is_in_water(me) && sim.dist_sqr_between(me, a) < 100.0
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.flee_ticks = 0;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.flee_ticks += 1;
        let Some(a) = SquidFleeGoal::attacker(sim, me) else { return };
        let (p, q) = (sim.entities[me].pos, sim.entities[a].pos);
        let mut flee = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        let at = crate::path::containing(p[0] + flee[0], p[1] + flee[1], p[2] + flee[2]);
        let water = sim.fluid_at(at).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        let air = sim.is_air(sim.get(at));
        if water || air {
            let length = (flee[0] * flee[0] + flee[1] * flee[1] + flee[2] * flee[2]).sqrt();
            if length > 0.0 {
                // `fleeTo.normalize()` is called and its result dropped, so the vector keeps its
                // length.
                let mut avoid = 3.0;
                if length > 5.0 {
                    avoid -= (length - 5.0) / 5.0;
                }
                if avoid > 0.0 {
                    flee = [flee[0] * avoid, flee[1] * avoid, flee[2] * avoid];
                }
            }
            if air {
                flee[1] = 0.0;
            }
            sim.squid_mut(me).movement_vector = [flee[0] / 20.0, flee[1] / 20.0, flee[2] / 20.0];
        }
        // Every tenth tick a bubble, a particle the server does not draw for.
    }
}
