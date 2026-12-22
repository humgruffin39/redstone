//! `Breeze`, with `BreezeAi`, `BreezeUtil`, its behaviors (`Shoot`, `LongJump`,
//! `ShootWhenStuck`, `Slide`, `SlideToTargetSink`) and `BreezeAttackEntitySensor`: a mob that
//! attacks players and iron golems, sliding about them, leaping behind them and shooting wind
//! charges at them. It turns arrows and other projectiles back, but not wind charges, and no
//! breeze can hurt another.

use crate::Sim;
use crate::entity::EntityKind;
use crate::fluids::FluidKind;
use crate::living::DamageSource;
use crate::minecart::wrap_degrees;
use crate::mob::brain::behaviors::combat::{start_attacking, stop_attacking_if_target_invalid};
use crate::mob::brain::behaviors::jump::jump_vector_for_angle;
use crate::mob::brain::behaviors::{
    MoveToTargetSink, direction_from_rotation, look_at_target_sink, random_stroll, swim,
};
use crate::mob::brain::sensors::PlayerSensor;
use crate::mob::brain::{
    Activity, Behavior, Brain, DoNothing, HurtBySensor, Memory, MemoryStatus, MemoryValue, NearestLivingEntitySensor,
    Sensor, Task, WalkTarget, priorities, run_one,
};
use crate::mob::goals::no_creative_or_spectator;
use crate::mob::util::atan2;
use crate::mob::{MobExt, MobKind};
use crate::path::{PathType, containing};
use crate::projectile::Deflection;
use rdk_core::{Dir, Pos};
use std::any::Any;

/// `Shoot.SHOOT_INITIAL_DELAY_TICKS`: `Math.round(15.0F)`.
const SHOOT_INITIAL_DELAY: i64 = 15;
/// `Shoot.SHOOT_RECOVER_DELAY_TICKS`: `Math.round(4.0F)`.
const SHOOT_RECOVER_DELAY: i64 = 4;
/// `Shoot.SHOOT_COOLDOWN_TICKS`: `Math.round(10.0F)`.
const SHOOT_COOLDOWN: i64 = 10;
/// `LongJump.INHALING_DURATION_TICKS`: `Math.round(10.0F)`.
const INHALING_DURATION: i64 = 10;
/// `LongJump.ALLOWED_ANGLES`.
const ALLOWED_ANGLES: [i32; 5] = [40, 55, 60, 75, 80];
/// `BreezeAi.TICKS_TO_REMEMBER_SEEN_TARGET`.
const TICKS_TO_REMEMBER_SEEN_TARGET: i32 = 100;

/// The poses a breeze takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BreezePose {
    #[default]
    Standing,
    Sliding,
    Shooting,
    Inhaling,
    LongJumping,
}

/// A breeze's own state.
#[derive(Clone, Debug, Default)]
pub struct BreezeExt {
    pub pose: BreezePose,
    /// `soundTick`: ticks to the next whirl.
    sound_tick: i32,
    /// The count `Sensor.rememberPositives` keeps for its fight's `wasEntityAttackableLastNTicks`.
    positives_left: i32,
}

impl MobExt for BreezeExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &BreezeExt {
    sim.mob_ext::<BreezeExt>(i).expect("a breeze")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut BreezeExt {
    sim.mob_ext_mut::<BreezeExt>(i).expect("a breeze")
}

fn pose(sim: &Sim, i: usize) -> BreezePose {
    ext(sim, i).pose
}

/// `setPose`: a breeze is the same size in every pose.
fn set_pose(sim: &mut Sim, i: usize, p: BreezePose) {
    ext_mut(sim, i).pose = p;
}

fn is_breeze(sim: &Sim, j: usize) -> bool {
    sim.is_mob(j) && sim.living(j).id == "minecraft:breeze"
}

fn in_water(sim: &Sim, i: usize) -> bool {
    sim.is_in_water(i)
}

fn follow_range(sim: &Sim, i: usize) -> f64 {
    sim.living(i).attributes.value("minecraft:follow_range")
}

/// `Entity.lookAt(EntityAnchorArgument.Anchor.EYES, pos)`.
fn look_at(sim: &mut Sim, i: usize, at: [f64; 3]) {
    let e = &sim.entities[i];
    let from = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
    let (xd, yd, zd) = (at[0] - from[0], at[1] - from[1], at[2] - from[2]);
    let sd = (xd * xd + zd * zd).sqrt();
    let pi = std::f32::consts::PI as f64;
    let x_rot = wrap_degrees((-(atan2(yd, sd) * 180.0 / pi)) as f32);
    let y_rot = wrap_degrees((atan2(zd, xd) * 180.0 / pi) as f32 - 90.0);
    let l = sim.living_mut(i);
    l.x_rot = x_rot;
    l.y_rot = y_rot;
    l.y_head_rot = y_rot;
    l.x_rot_o = x_rot;
    l.y_rot_o = y_rot;
}

/// `getFiringYPosition`.
fn firing_y(sim: &Sim, i: usize) -> f64 {
    let e = &sim.entities[i];
    e.pos[1] + (e.size().1 / 2.0) as f64 + 0.3f32 as f64
}

/// `withinInnerCircleRange`: within 4 across and 10 up or down of the centre of its block.
fn within_inner_circle(sim: &Sim, i: usize, target: [f64; 3]) -> bool {
    let b = sim.entities[i].block_pos();
    let c = [b.x as f64 + 0.5, b.y as f64 + 0.5, b.z as f64 + 0.5];
    let (dx, dy, dz) = (c[0] - target[0], c[1] - target[1], c[2] - target[2]);
    dx * dx + dz * dz < 16.0 && dy.abs() < 10.0
}

/// `BreezeUtil.randomPointBehindTarget`: 4 to 8 blocks behind where the enemy's head faces,
/// spread about a quarter turn.
fn random_point_behind_target(sim: &mut Sim, me: usize, enemy: usize) -> [f64; 3] {
    let head = sim.living(enemy).y_head_rot;
    let r = &mut sim.entities[me].random;
    // RANDOM: `random.nextGaussian()` for the angle, then `random.nextFloat()` for the distance.
    let view = head + 180.0 + r.next_gaussian() as f32 * 90.0 / 2.0;
    let f = r.next_float();
    let dist = 4.0 + f * (8.0 - 4.0);
    let d = direction_from_rotation(0.0, view);
    let p = sim.entities[enemy].pos;
    let s = dist as f64;
    [p[0] + d[0] * s, p[1] + d[1] * s, p[2] + d[2] * s]
}

/// `BreezeUtil.hasLineOfSight`: no block's collision shape between it and `target`, which is
/// near enough.
fn has_line_of_sight(sim: &Sim, i: usize, target: [f64; 3]) -> bool {
    let from = sim.entities[i].pos;
    let d = [target[0] - from[0], target[1] - from[1], target[2] - from[2]];
    if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > follow_range(sim, i).max(50.0) {
        return false;
    }
    sim.clip_hit(from, target, &sim.coll_ctx(i)).miss
}

/// `Slide.randomPointInMiddleCircle`: toward the enemy, to 4 to 8 blocks short of it.
fn random_point_in_middle_circle(sim: &mut Sim, me: usize, enemy: usize) -> [f64; 3] {
    let p = sim.entities[me].pos;
    let t = sim.entities[enemy].pos;
    let d = [t[0] - p[0], t[1] - p[1], t[2] - p[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    // RANDOM: `breeze.getRandom().nextDouble()`.
    let f = sim.entities[me].random.next_double();
    let dist = len - (8.0 + f * (4.0 - 8.0));
    let n = normalize(d);
    [p[0] + n[0] * dist, p[1] + n[1] * dist, p[2] + n[2] * dist]
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / l, v[1] / l, v[2] / l] }
}

/// `isInFluidDeeperThan(getFluidJumpThreshold(), ENTITY_FLOATABLE) || isInLava()`.
fn deep_in_fluid(sim: &Sim, i: usize) -> bool {
    let e = &sim.entities[i];
    e.in_water.max(e.in_lava) > sim.fluid_jump_threshold(i) || sim.is_in_lava(i)
}

// Shooting.

/// `Shoot`: with `BREEZE_SHOOT` set and its target within 16 blocks, it draws breath for 15
/// ticks, then shoots a wind charge at it, and another each 4 ticks it keeps on.
#[derive(Clone, Debug)]
struct Shoot;

impl Task for Shoot {
    fn name(&self) -> &'static str {
        "Shoot"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        if pose(sim, me) != BreezePose::Standing {
            return false;
        }
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        let (a, b) = (sim.entities[me].pos, sim.entities[t].pos);
        let d = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
        let within = d < 256.0;
        if !within {
            sim.brain_mut(me).erase(Memory::BreezeShoot);
        }
        within
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        b.has_memory(Memory::AttackTarget) && b.has_memory(Memory::BreezeShoot)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if sim.brain(me).has_memory(Memory::AttackTarget) {
            set_pose(sim, me, BreezePose::Shooting);
        }
        sim.brain_mut(me).set_with_expiry(Memory::BreezeShootCharging, MemoryValue::Unit, SHOOT_INITIAL_DELAY);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if pose(sim, me) == BreezePose::Shooting {
            set_pose(sim, me, BreezePose::Standing);
        }
        let b = sim.brain_mut(me);
        b.set_with_expiry(Memory::BreezeShootCooldown, MemoryValue::Unit, SHOOT_COOLDOWN);
        b.erase(Memory::BreezeShoot);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let tp = sim.entities[t].pos;
        look_at(sim, me, tp);
        let b = sim.brain(me);
        if b.has_memory(Memory::BreezeShootCharging) || b.has_memory(Memory::BreezeShootRecovering) {
            return;
        }
        sim.brain_mut(me).set_with_expiry(Memory::BreezeShootRecovering, MemoryValue::Unit, SHOOT_RECOVER_DELAY);
        let p = sim.entities[me].pos;
        let scale = if sim.entities[t].vehicle.is_some() { 0.8 } else { 0.3 };
        let xd = tp[0] - p[0];
        let yd = tp[1] + sim.entities[t].size().1 as f64 * scale - firing_y(sim, me);
        let zd = tp[2] - p[2];
        // `new BreezeWindCharge(breeze, level)`: at its firing height, owned by it.
        let at = [p[0], firing_y(sim, me), p[2]];
        let kind = EntityKind::WindCharge { acceleration: 0.0, no_deflect: 0, breeze: true };
        let j = sim.add_entity(kind, at, [0.0; 3]);
        sim.set_projectile_owner(j, Some(me));
        let uncertainty = (5 - sim.difficulty_id() * 4) as f32;
        sim.shoot(j, [xd, yd, zd], 0.7, uncertainty);
    }
}

/// `ShootWhenStuck`: riding, in water or levitating, it may only shoot.
#[derive(Clone, Debug)]
struct ShootWhenStuck;

impl Task for ShootWhenStuck {
    fn name(&self) -> &'static str {
        "ShootWhenStuck"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].vehicle.is_some() || in_water(sim, me) || sim.living(me).has_effect("minecraft:levitation")
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).set_with_expiry(Memory::BreezeShoot, MemoryValue::Unit, 60);
    }
}

// Leaping.

/// `LongJump`: on the ground or in water, with room above and its target 4 to 24 blocks off,
/// it picks a place behind the target it can see, draws breath for 10 ticks and leaps there.
/// Landing, it may shoot.
#[derive(Clone, Debug)]
struct LongJump;

impl LongJump {
    /// `LongJump.canRun`.
    fn can_run(sim: &mut Sim, me: usize) -> bool {
        if !sim.entities[me].on_ground && !in_water(sim, me) {
            return false;
        }
        if deep_in_fluid(sim, me) {
            return false;
        }
        if sim.brain(me).has_memory(Memory::BreezeJumpTarget) {
            return true;
        }
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        let (a, b) = (sim.entities[me].pos, sim.entities[t].pos);
        let range = follow_range(sim, me);
        // `outOfAggroRange`: `closerThan(breeze, followRange)`.
        let d2 = (b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2);
        if d2 >= range * range {
            sim.brain_mut(me).erase(Memory::AttackTarget);
            return false;
        }
        // `tooCloseForJump`: `distanceTo` in floats.
        let f = [(b[0] - a[0]) as f32, (b[1] - a[1]) as f32, (b[2] - a[2]) as f32];
        if (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt() - 4.0 <= 0.0 {
            return false;
        }
        if !LongJump::can_jump_from_current_position(sim, me) {
            return false;
        }
        let behind = random_point_behind_target(sim, me, t);
        let Some(target) = LongJump::snap_to_surface(sim, me, behind) else { return false };
        if sim.block_dangerous(target.below()) {
            return false;
        }
        let center = |p: Pos| [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
        if !has_line_of_sight(sim, me, center(target))
            && !has_line_of_sight(sim, me, center(target.offset_n(Dir::Up, 4)))
        {
            return false;
        }
        sim.brain_mut(me).set(Memory::BreezeJumpTarget, MemoryValue::Pos(target));
        true
    }

    /// `canJumpFromCurrentPosition`: not from honey, and four blocks of air or water above.
    fn can_jump_from_current_position(sim: &Sim, me: usize) -> bool {
        let pos = sim.entities[me].block_pos();
        if sim.p.info(sim.get(pos)).id == "minecraft:honey_block" {
            return false;
        }
        (1..=4).all(|k| {
            let p = pos.offset_n(Dir::Up, k);
            sim.is_air(sim.get(p)) || sim.fluid_at(p).is_some_and(|f| f.kind == FluidKind::Water)
        })
    }

    /// `snapToSurface`: the block above the first surface within 10 blocks below the point, or
    /// failing that above it.
    fn snap_to_surface(sim: &Sim, me: usize, at: [f64; 3]) -> Option<Pos> {
        let ctx = sim.coll_ctx(me);
        for dy in [-10.0, 10.0] {
            let hit = sim.clip_hit(at, [at[0], at[1] + dy, at[2]], &ctx);
            if !hit.miss {
                return Some(containing(hit.loc[0], hit.loc[1], hit.loc[2]).above());
            }
        }
        None
    }

    /// `calculateOptimalJumpVector`: the allowed angles shuffled, the first that reaches, with
    /// jump boost added along its rise.
    fn optimal_jump_vector(sim: &mut Sim, me: usize, target: [f64; 3]) -> Option<[f64; 3]> {
        let mut angles = ALLOWED_ANGLES.to_vec();
        // RANDOM: `Util.shuffledCopy(ALLOWED_ANGLES, breeze.getRandom())`: from the end, a swap
        // with `nextInt(i)`.
        let r = &mut sim.entities[me].random;
        for k in (2..=angles.len()).rev() {
            let j = r.next_int(k as i32) as usize;
            angles.swap(k - 1, j);
        }
        let max_velocity = 0.058333334f32 * follow_range(sim, me) as f32;
        for a in angles {
            if let Some(v) = jump_vector_for_angle(sim, me, target, max_velocity, a, None) {
                if sim.living(me).has_effect("minecraft:jump_boost") {
                    let up = normalize(v)[1] * sim.jump_boost_power(me) as f64;
                    return Some([v[0], v[1] + up, v[2]]);
                }
                return Some(v);
            }
        }
        None
    }
}

impl Task for LongJump {
    fn name(&self) -> &'static str {
        "LongJump"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        LongJump::can_run(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        pose(sim, me) != BreezePose::Standing && !sim.brain(me).has_memory(Memory::BreezeJumpCooldown)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if !sim.brain(me).has_memory(Memory::BreezeJumpInhaling) {
            sim.brain_mut(me).set_with_expiry(Memory::BreezeJumpInhaling, MemoryValue::Unit, INHALING_DURATION);
        }
        set_pose(sim, me, BreezePose::Inhaling);
        if let Some(t) = sim.brain(me).get_pos(Memory::BreezeJumpTarget) {
            look_at(sim, me, [t.x as f64 + 0.5, t.y as f64 + 0.5, t.z as f64 + 0.5]);
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let water = in_water(sim, me);
        if !water && sim.brain(me).has_memory(Memory::BreezeLeavingWater) {
            sim.brain_mut(me).erase(Memory::BreezeLeavingWater);
        }
        let p = pose(sim, me);
        if !sim.brain(me).has_memory(Memory::BreezeJumpInhaling) && p == BreezePose::Inhaling {
            let target = sim.brain(me).get_pos(Memory::BreezeJumpTarget);
            let v = target
                .and_then(|t| LongJump::optimal_jump_vector(sim, me, [t.x as f64 + 0.5, t.y as f64, t.z as f64 + 0.5]));
            let Some(v) = v else {
                set_pose(sim, me, BreezePose::Standing);
                return;
            };
            if water {
                sim.brain_mut(me).set(Memory::BreezeLeavingWater, MemoryValue::Unit);
            }
            set_pose(sim, me, BreezePose::LongJumping);
            let l = sim.living_mut(me);
            l.y_rot = l.y_body_rot;
            l.discard_friction = true;
            sim.entities[me].vel = v;
        } else if p == BreezePose::LongJumping
            && (sim.entities[me].on_ground || water && !sim.brain(me).has_memory(Memory::BreezeLeavingWater))
        {
            set_pose(sim, me, BreezePose::Standing);
            sim.living_mut(me).discard_friction = false;
            let hurt = sim.brain(me).has_memory(Memory::HurtBy);
            let b = sim.brain_mut(me);
            b.set_with_expiry(Memory::BreezeJumpCooldown, MemoryValue::Unit, if hurt { 2 } else { 10 });
            b.set_with_expiry(Memory::BreezeShoot, MemoryValue::Unit, 100);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if matches!(pose(sim, me), BreezePose::LongJumping | BreezePose::Inhaling) {
            set_pose(sim, me, BreezePose::Standing);
        }
        let b = sim.brain_mut(me);
        b.erase(Memory::BreezeJumpTarget);
        b.erase(Memory::BreezeJumpInhaling);
        b.erase(Memory::BreezeLeavingWater);
    }
}

// Sliding.

/// `Slide`: standing on the ground out of water, it picks where to slide: away from a target
/// within 4 blocks if it can, else behind the target or toward it.
#[derive(Clone, Debug)]
struct Slide;

impl Task for Slide {
    fn name(&self) -> &'static str {
        "Slide"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].on_ground && !in_water(sim, me) && pose(sim, me) == BreezePose::Standing
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(enemy) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        let ep = sim.entities[enemy].pos;
        let mut position = None;
        if within_inner_circle(sim, me, ep) {
            // RANDOM: `DefaultRandomPos.getPosAway(breeze, 5, 5, enemy.position())`, from the
            // breeze's generator.
            if let Some(p) = sim.mob_default_random_pos_away(me, 5, 5, ep) {
                let d2 = |a: [f64; 3]| (a[0] - ep[0]).powi(2) + (a[1] - ep[1]).powi(2) + (a[2] - ep[2]).powi(2);
                if has_line_of_sight(sim, me, p) && d2(p) > d2(sim.entities[me].pos) {
                    position = Some(p);
                }
            }
        }
        let position = match position {
            Some(p) => p,
            // RANDOM: `breeze.getRandom().nextBoolean()`.
            None if sim.entities[me].random.next_bool() => random_point_behind_target(sim, me, enemy),
            None => random_point_in_middle_circle(sim, me, enemy),
        };
        sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget::to_point(position, 0.6, 1)));
    }
}

/// `BreezeAi.SlideToTargetSink`: a `MoveToTargetSink` that slides, and once done may shoot.
#[derive(Clone, Debug)]
struct SlideToTargetSink(MoveToTargetSink);

impl Task for SlideToTargetSink {
    fn name(&self) -> &'static str {
        "SlideToTargetSink"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.check_extra_start_conditions(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        self.0.can_still_use(sim, me, time)
    }

    fn times_out(&self) -> bool {
        self.0.times_out()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.0.start(sim, me, time);
        set_pose(sim, me, BreezePose::Sliding);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.0.tick(sim, me, time);
    }

    fn stop_timed(&mut self, sim: &mut Sim, me: usize, time: i64, timed_out: bool) {
        self.0.stop_timed(sim, me, time, timed_out);
        set_pose(sim, me, BreezePose::Standing);
        if sim.brain(me).has_memory(Memory::AttackTarget) {
            sim.brain_mut(me).set_with_expiry(Memory::BreezeShoot, MemoryValue::Unit, 60);
        }
    }
}

// Sensing.

/// `BreezeAttackEntitySensor`: the nearest living entities, and of them the first it may
/// attack that is not a creative or spectating player.
#[derive(Clone, Debug)]
struct BreezeAttackEntitySensor;

impl Sensor for BreezeAttackEntitySensor {
    fn name(&self) -> &'static str {
        "BreezeAttackEntitySensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestLivingEntities, Memory::NearestVisibleLivingEntities, Memory::NearestAttackable]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        NearestLivingEntitySensor.do_tick(sim, me);
        let near: Vec<usize> = match sim.brain(me).get(Memory::NearestLivingEntities) {
            Some(MemoryValue::Entities(v)) => v.iter().filter_map(|&u| sim.index_of(u)).collect(),
            _ => Vec::new(),
        };
        let found = near.into_iter().find(|&j| no_creative_or_spectator(sim, j) && sim.sensor_entity_attackable(me, j));
        match found {
            Some(j) => {
                let uid = sim.entities[j].uid;
                sim.brain_mut(me).set(Memory::NearestAttackable, MemoryValue::Entity(uid));
            }
            None => sim.brain_mut(me).erase(Memory::NearestAttackable),
        }
    }
}

/// The fight's `StopAttackingIfTargetInvalid` condition: `wasEntityAttackableLastNTicks(body,
/// 100).negate()`, which goes on trusting a target for 100 asks after it was last attackable.
fn target_lost(sim: &mut Sim, me: usize, t: usize) -> bool {
    if sim.sensor_entity_attackable(me, t) {
        ext_mut(sim, me).positives_left = TICKS_TO_REMEMBER_SEEN_TARGET;
        return false;
    }
    let e = ext_mut(sim, me);
    e.positives_left -= 1;
    e.positives_left < 0
}

/// `Breeze`.
#[derive(Debug)]
pub struct Breeze;

impl MobKind for Breeze {
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(BreezeExt::default()))
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::OnTopOfTrapdoor, -1.0);
        m.set_malus(PathType::Fire, -1.0);
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(0, vec![swim(0.8), look_at_target_sink(45, 90)]);
        let slide_sink =
            Behavior::new(SlideToTargetSink(MoveToTargetSink::new(None)), MoveToTargetSink::entry(), 20, 40).boxed();
        let stroll = run_one(sim, Vec::new(), vec![(DoNothing::boxed(20, 100), 1), (random_stroll(0.6), 2)]);
        let idle = vec![
            (0, start_attacking(|_, _| true, |sim, me| sim.brain_entity(me, Memory::NearestAttackable))),
            (
                1,
                start_attacking(
                    |_, _| true,
                    |sim, me| match sim.brain(me).get(Memory::HurtBy) {
                        Some(MemoryValue::HurtBy(h)) => {
                            h.causing.and_then(|u| sim.index_of(u)).filter(|&j| sim.is_living(j))
                        }
                        _ => None,
                    },
                ),
            ),
            (2, slide_sink),
            (3, stroll.boxed()),
        ];
        let fight = vec![
            (0, stop_attacking_if_target_invalid(target_lost, |_, _, _| {}, true)),
            (
                1,
                Behavior::new(
                    Shoot,
                    vec![
                        (Memory::AttackTarget, MemoryStatus::ValuePresent),
                        (Memory::BreezeShootCooldown, MemoryStatus::ValueAbsent),
                        (Memory::BreezeShootCharging, MemoryStatus::ValueAbsent),
                        (Memory::BreezeShootRecovering, MemoryStatus::ValueAbsent),
                        (Memory::BreezeShoot, MemoryStatus::ValuePresent),
                        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                        (Memory::BreezeJumpTarget, MemoryStatus::ValueAbsent),
                    ],
                    (SHOOT_INITIAL_DELAY + 1 + SHOOT_RECOVER_DELAY) as i32,
                    (SHOOT_INITIAL_DELAY + 1 + SHOOT_RECOVER_DELAY) as i32,
                )
                .boxed(),
            ),
            (
                2,
                Behavior::new(
                    LongJump,
                    vec![
                        (Memory::AttackTarget, MemoryStatus::ValuePresent),
                        (Memory::BreezeJumpCooldown, MemoryStatus::ValueAbsent),
                        (Memory::BreezeJumpInhaling, MemoryStatus::Registered),
                        (Memory::BreezeJumpTarget, MemoryStatus::Registered),
                        (Memory::BreezeShoot, MemoryStatus::ValueAbsent),
                        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                        (Memory::BreezeLeavingWater, MemoryStatus::Registered),
                    ],
                    200,
                    200,
                )
                .boxed(),
            ),
            (
                3,
                Behavior::with_default_duration(
                    ShootWhenStuck,
                    vec![
                        (Memory::AttackTarget, MemoryStatus::ValuePresent),
                        (Memory::BreezeJumpInhaling, MemoryStatus::ValueAbsent),
                        (Memory::BreezeJumpTarget, MemoryStatus::ValueAbsent),
                        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                        (Memory::BreezeShoot, MemoryStatus::ValueAbsent),
                    ],
                )
                .boxed(),
            ),
            (
                4,
                Behavior::with_default_duration(
                    Slide,
                    vec![
                        (Memory::AttackTarget, MemoryStatus::ValuePresent),
                        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                        (Memory::BreezeJumpCooldown, MemoryStatus::ValueAbsent),
                        (Memory::BreezeShoot, MemoryStatus::ValueAbsent),
                    ],
                )
                .boxed(),
            ),
        ];
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(BreezeAttackEntitySensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Fight,
            fight,
            vec![(Memory::AttackTarget, MemoryStatus::ValuePresent), (Memory::WalkTarget, MemoryStatus::ValueAbsent)],
            Vec::new(),
        );
        b.finish();
        b.set_default_activity(Activity::Fight);
        b.use_default_activity();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a breeze picks whether to stroll or wait (`RunOne`) in an order drawn from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    /// `customServerAiStep`: the brain, then `BreezeAi.updateActivity`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Fight, Activity::Idle]);
    }

    /// `tick` before `super.tick()`: a draw for the ground particles while it stands, shoots
    /// or draws breath, and the whirl's countdown.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        if matches!(pose(sim, i), BreezePose::Shooting | BreezePose::Inhaling | BreezePose::Standing) {
            // RANDOM: `emitGroundParticles(1 + this.getRandom().nextInt(1))`.
            sim.entities[i].random.next_int(1);
        }
        let st = ext(sim, i).sound_tick;
        let st = if st == 0 {
            // RANDOM: `this.random.nextIntBetweenInclusive(1, 80)`.
            sim.entities[i].random.next_int(80) + 1
        } else {
            st - 1
        };
        ext_mut(sim, i).sound_tick = st;
        if st == 0 {
            // RANDOM: `playWhirlSound`: the pitch's then the volume's `nextFloat()`.
            let r = &mut sim.entities[i].random;
            r.next_float();
            r.next_float();
        }
    }

    /// `playAmbientSound`: `playLocalSound`, which on the server draws nothing.
    fn play_ambient_sound(&self, _sim: &mut Sim, _i: usize) {}

    fn can_attack(&self, sim: &Sim, _i: usize, target: usize) -> bool {
        sim.is_player(target) || sim.living(target).id == "minecraft:iron_golem"
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        30.0
    }

    fn head_rot_speed(&self, _sim: &Sim, _i: usize) -> f32 {
        25.0
    }

    /// `isInvulnerableTo`: a breeze is not hurt by another, nor by its own wind.
    fn invulnerable_to(&self, sim: &Sim, _i: usize, src: &DamageSource) -> bool {
        src.causing.and_then(|u| sim.index_of(u)).is_some_and(|j| is_breeze(sim, j))
    }

    /// `getFluidJumpThreshold`: its eye height.
    fn fluid_jump_threshold(&self, sim: &Sim, i: usize) -> Option<f64> {
        Some(sim.entities[i].eye_height() as f64)
    }

    /// `getMovementEmission`: `EVENTS`.
    fn movement_emission(&self) -> (bool, bool) {
        (false, true)
    }

    /// `deflection`: wind charges hit it; other projectiles are turned back.
    fn deflection(&self, sim: &Sim, i: usize, projectile: usize) -> Deflection {
        if matches!(sim.entities[projectile].kind, EntityKind::WindCharge { .. }) {
            Deflection::None
        } else if sim.entity_type_is(i, "minecraft:deflects_projectiles") {
            Deflection::Reverse
        } else {
            Deflection::None
        }
    }
}

impl Sim {
    /// The pose of the breeze with id `uid`, if there is one.
    pub fn breeze_pose(&self, uid: u64) -> Option<BreezePose> {
        let i = self.index_of(uid)?;
        self.mob_ext::<BreezeExt>(i).map(|e| e.pose)
    }
}
