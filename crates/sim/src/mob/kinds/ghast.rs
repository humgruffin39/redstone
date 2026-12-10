//! `Ghast`: a big floating monster that drifts to random points within sixteen blocks, turns
//! the way it drifts (or to its target), and shoots a large fireball at a player it sees within
//! 64 blocks every two seconds. Its move control, float goal and look goal serve `HappyGhast`
//! too.

use crate::Sim;
use crate::entity::{Aabb, EntityKind};
use crate::goal_basics;
use crate::living::DamageSource;
use crate::mob::control::{MoveKind, Operation};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::NearestAttackableTargetGoal;
use crate::mob::util::{atan2, cos, sin};
use crate::mob::{EntityFilter, MobExt, MobKind};
use crate::world::{MAX_Y, MIN_Y};
use rdk_core::Pos;
use rdk_core::data::flags;
use std::any::Any;

/// `minecraft:ghast`.
#[derive(Debug)]
pub struct Ghast;

/// `GhastMoveControl.floatDuration`, and what a ghast keeps: `explosionPower` and
/// `DATA_IS_CHARGING`.
#[derive(Clone, Debug)]
pub struct GhastExt {
    pub float_duration: i32,
    pub explosion_power: i32,
    pub charging: bool,
}

impl MobExt for GhastExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    /// `Ghast.isCharging` of the ghast with id `uid`.
    pub fn ghast_charging(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<GhastExt>(i).map(|g| g.charging)
    }

    /// `Entity.calculateViewVector(xRot, yRot)` with `getViewVector(1.0F)`'s head yaw.
    pub(crate) fn view_vector(&self, i: usize) -> [f64; 3] {
        let l = self.living(i);
        let x_rad = l.x_rot * (std::f32::consts::PI / 180.0);
        let y_rad = -l.y_head_rot * (std::f32::consts::PI / 180.0);
        let (y_cos, y_sin) = (cos(y_rad as f64), sin(y_rad as f64));
        let (x_cos, x_sin) = (cos(x_rad as f64), sin(x_rad as f64));
        [(y_sin * x_cos) as f64, -x_sin as f64, (y_cos * x_cos) as f64]
    }

    /// `LivingEntity.travelFlying(input, waterSpeed, lavaSpeed, airSpeed)`.
    pub(crate) fn travel_flying(&mut self, i: usize, input: [f64; 3], water: f32, lava: f32, air: f32) {
        let (speed, drag) = if self.is_in_water(i) {
            (water, 0.8f32 as f64)
        } else if !self.entities[i].first_tick && self.entities[i].in_lava > 0.0 {
            (lava, 0.5)
        } else {
            (air, 0.91f32 as f64)
        };
        self.move_relative(i, speed, input);
        let v = self.entities[i].vel;
        self.entity_move(i, v);
        if !self.entities[i].alive {
            return;
        }
        let v = &mut self.entities[i].vel;
        v[0] *= drag;
        v[1] *= drag;
        v[2] *= drag;
    }

    /// `Heightmap.Types.MOTION_BLOCKING` of a column: one above the highest block that blocks
    /// motion or holds a fluid.
    pub(crate) fn motion_blocking_height(&self, x: i32, z: i32) -> i32 {
        for y in (MIN_Y..=MAX_Y).rev() {
            let p = Pos::new(x, y, z);
            let s = self.get(p);
            let id = &self.p.info(s).id;
            let blocks = self.p.has_flag(s, flags::SOLID) && id != "minecraft:cobweb" && id != "minecraft:bamboo_sapling";
            if blocks || self.fluid_at(p).is_some() {
                return y + 1;
            }
        }
        MIN_Y
    }

    /// `GhastMoveControl.tick`: every two to six ticks a push toward the wanted point, if the
    /// way there is clear; `careful` (a happy ghast) also keeps away from what it avoids.
    pub(crate) fn ghast_move_tick(&mut self, i: usize, careful: bool, stopped: bool, float_duration: &mut i32) {
        if stopped {
            self.mob_mut(i).move_control.operation = Operation::Wait;
            // `Mob.stopInPlace`.
            self.mob_nav_stop(i);
            let l = self.living_mut(i);
            l.xxa = 0.0;
            l.yya = 0.0;
            self.mob_set_speed(i, 0.0);
            self.entities[i].vel = [0.0; 3];
        }
        let mc = self.mob(i).move_control.clone();
        if mc.operation != Operation::MoveTo {
            return;
        }
        let fd = *float_duration;
        *float_duration = fd - 1;
        if fd > 0 {
            return;
        }
        // RANDOM: `this.floatDuration + this.mob.getRandom().nextInt(5) + 2`.
        *float_duration = *float_duration + self.entities[i].random.next_int(5) + 2;
        let p = self.entities[i].pos;
        let travel = [mc.wanted[0] - p[0], mc.wanted[1] - p[1], mc.wanted[2] - p[2]];
        if self.ghast_can_reach(i, travel, careful) {
            let n = crate::entity::normalize(travel);
            let s = self.living(i).attributes.value("minecraft:flying_speed") * 5.0 / 3.0;
            let v = &mut self.entities[i].vel;
            v[0] += n[0] * s;
            v[1] += n[1] * s;
            v[2] += n[2] * s;
        } else {
            self.mob_mut(i).move_control.operation = Operation::Wait;
        }
    }

    /// `GhastMoveControl.canReach`: every block the box would sweep through on the way
    /// (`BlockGetter.forEachBlockIntersectedBetween`, taken here as every block of the swept
    /// box, which gives the same answer) is passable; a careful one also wants the blocks around
    /// the destination clear.
    fn ghast_can_reach(&self, i: usize, travel: [f64; 3], careful: bool) -> bool {
        let aabb = self.entities[i].aabb();
        let dest = shift(&aabb, travel);
        if careful {
            let around = [dest[0] - 1.0, dest[1] - 1.0, dest[2] - 1.0, dest[3] + 1.0, dest[4] + 1.0, dest[5] + 1.0];
            for p in blocks_in(&around) {
                if !self.ghast_traversal_possible(i, None, p, false, false, careful) {
                    return false;
                }
            }
        }
        let in_water = self.is_in_water(i);
        let in_lava = !self.entities[i].first_tick && self.entities[i].in_lava > 0.0;
        let start = self.entities[i].pos;
        let end = [start[0] + travel[0], start[1] + travel[1], start[2] + travel[2]];
        let swept = [
            aabb[0].min(dest[0]),
            aabb[1].min(dest[1]),
            aabb[2].min(dest[2]),
            aabb[3].max(dest[3]),
            aabb[4].max(dest[4]),
            aabb[5].max(dest[5]),
        ];
        for p in blocks_in(&swept) {
            // `aabb.intersects(blockPos)`: what it is already in does not stop it.
            let cell = [p.x as f64, p.y as f64, p.z as f64, p.x as f64 + 1.0, p.y as f64 + 1.0, p.z as f64 + 1.0];
            if overlaps(&aabb, &cell) {
                continue;
            }
            if !self.ghast_traversal_possible(i, Some((start, end)), p, in_water, in_lava, careful) {
                return false;
            }
        }
        true
    }

    /// `GhastMoveControl.blockTraversalPossible`.
    fn ghast_traversal_possible(
        &self,
        i: usize,
        sweep: Option<([f64; 3], [f64; 3])>,
        p: Pos,
        water_ok: bool,
        lava_ok: bool,
        careful: bool,
    ) -> bool {
        let s = self.get(p);
        if self.is_air(s) {
            return true;
        }
        let boxes: Vec<Aabb> = self
            .collision_boxes(s, p, &crate::mob::control::empty_ctx())
            .into_iter()
            .map(|b| shift(&b, [p.x as f64, p.y as f64, p.z as f64]))
            .collect();
        let no_collisions = match sweep {
            Some((from, to)) => !self.collided_moving_from(i, from, to, &boxes),
            None => boxes.is_empty(),
        };
        if !careful {
            return no_collisions;
        }
        if self.p.info(s).has_tag("minecraft:happy_ghast_avoids") {
            return false;
        }
        if let Some(f) = self.fluid_at(p) {
            let hit = match sweep {
                None => true,
                Some((from, to)) => {
                    let h = self.fluid_height(p) as f64;
                    let fb = [p.x as f64, p.y as f64, p.z as f64, p.x as f64 + 1.0, p.y as f64 + h, p.z as f64 + 1.0];
                    self.collided_moving_from(i, from, to, &[fb])
                }
            };
            if hit {
                return match f.kind {
                    crate::fluids::FluidKind::Water => water_ok,
                    crate::fluids::FluidKind::Lava => lava_ok,
                };
            }
        }
        no_collisions
    }

    /// `Entity.collidedWithShapeMovingFrom`, with `AABB.collidedAlongVector`.
    fn collided_moving_from(&self, i: usize, from: [f64; 3], to: [f64; 3], boxes: &[Aabb]) -> bool {
        let (w, h) = self.entities[i].size();
        let (w, h) = (w as f64, h as f64);
        let at = [from[0] - w / 2.0, from[1], from[2] - w / 2.0, from[0] + w / 2.0, from[1] + h, from[2] + w / 2.0];
        let c = [(at[0] + at[3]) / 2.0, (at[1] + at[4]) / 2.0, (at[2] + at[5]) / 2.0];
        let v = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let end = [c[0] + v[0], c[1] + v[1], c[2] + v[2]];
        let (hx, hy, hz) = ((at[3] - at[0]) * 0.5 - 1.0e-7, (at[4] - at[1]) * 0.5 - 1.0e-7, (at[5] - at[2]) * 0.5 - 1.0e-7);
        boxes.iter().any(|b| {
            let inf = [b[0] - hx, b[1] - hy, b[2] - hz, b[3] + hx, b[4] + hy, b[5] + hz];
            contains(&inf, end) || contains(&inf, c) || crate::inside::clip(&inf, c, end).is_some()
        })
    }

    /// `Ghast.faceMovementDirection`.
    pub(crate) fn face_movement_direction(&mut self, i: usize) {
        match self.mob_target(i) {
            None => {
                let v = self.entities[i].vel;
                let y = -(atan2(v[0], v[2]) as f32) * (180.0f32 / std::f32::consts::PI);
                let l = self.living_mut(i);
                l.y_rot = y;
                l.y_body_rot = y;
            }
            Some(t) => {
                if self.dist_sqr_between(t, i) < 4096.0 {
                    let (a, b) = (self.entities[t].pos, self.entities[i].pos);
                    let y = -(atan2(a[0] - b[0], a[2] - b[2]) as f32) * (180.0f32 / std::f32::consts::PI);
                    let l = self.living_mut(i);
                    l.y_rot = y;
                    l.y_body_rot = y;
                }
            }
        }
    }

    /// `GhastShootFireballGoal`'s shot: a large fireball four blocks out along the view, aimed
    /// at the target's middle.
    fn ghast_shoot(&mut self, i: usize, t: usize) {
        let view = self.view_vector(i);
        let me = self.entities[i].pos;
        let my_mid = me[1] + self.entities[i].size().1 as f64 * 0.5;
        let tp = self.entities[t].pos;
        let t_mid = tp[1] + self.entities[t].size().1 as f64 * 0.5;
        let dir = [tp[0] - (me[0] + view[0] * 4.0), t_mid - (0.5 + my_mid), tp[2] - (me[2] + view[2] * 4.0)];
        let power = self.mob_ext::<GhastExt>(i).map_or(1, |g| g.explosion_power);
        // `new LargeFireball(level, ghast, direction.normalize(), power)` at the ghast, then
        // `setPos(x + vx * 4, getY(0.5) + 0.5, entity.getZ() + vz * 4)`: the fireball's own z,
        // which is still the ghast's.
        let at = [me[0] + view[0] * 4.0, my_mid + 0.5, me[2] + view[2] * 4.0];
        let j = self.mob_shoot_fireball(i, me, crate::entity::normalize(dir), Some(power));
        self.set_entity_pos(j, at);
        self.entities[j].old_pos = at;
    }
}

/// An axis-aligned box moved by `d`.
fn shift(b: &Aabb, d: [f64; 3]) -> Aabb {
    [b[0] + d[0], b[1] + d[1], b[2] + d[2], b[3] + d[0], b[4] + d[1], b[5] + d[2]]
}

/// `AABB.intersects` (strict).
fn overlaps(a: &Aabb, b: &Aabb) -> bool {
    a[0] < b[3] && a[3] > b[0] && a[1] < b[4] && a[4] > b[1] && a[2] < b[5] && a[5] > b[2]
}

/// `AABB.contains(Vec3)`.
fn contains(b: &Aabb, p: [f64; 3]) -> bool {
    p[0] >= b[0] && p[0] < b[3] && p[1] >= b[1] && p[1] < b[4] && p[2] >= b[2] && p[2] < b[5]
}

/// `BlockPos.betweenClosed(aabb)`: the blocks from the floor of the minimum to the floor of the
/// maximum corner.
fn blocks_in(b: &Aabb) -> Vec<Pos> {
    let mut out = Vec::new();
    let (x0, y0, z0) = (b[0].floor() as i32, b[1].floor() as i32, b[2].floor() as i32);
    let (x1, y1, z1) = (b[3].floor() as i32, b[4].floor() as i32, b[5].floor() as i32);
    for x in x0..=x1 {
        for y in y0..=y1 {
            for z in z0..=z1 {
                out.push(Pos::new(x, y, z));
            }
        }
    }
    out
}

/// `Math.abs(target.getY() - this.getY()) <= 4.0`.
fn within_four_up_or_down(sim: &Sim, me: Option<usize>, t: usize) -> bool {
    me.is_some_and(|m| (sim.entities[t].pos[1] - sim.entities[m].pos[1]).abs() <= 4.0)
}

impl MobKind for Ghast {
    /// `Ghast.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.goals.add(5, RandomFloatAroundGoal { distance_to_blocks: 0 });
        m.goals.add(7, GhastLookGoal);
        m.goals.add(7, GhastShootFireballGoal { charge_time: 0 });
        m.targets.add(
            1,
            NearestAttackableTargetGoal::with(EntityFilter::Player, 10, true, false, Some(within_four_up_or_down)),
        );
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(GhastExt { float_duration: 0, explosion_power: 1, charging: false }))
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    /// `GhastMoveControl(ghast, false, () -> false)`.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        let mut fd = sim.mob_ext::<GhastExt>(i).map_or(0, |g| g.float_duration);
        sim.ghast_move_tick(i, false, false, &mut fd);
        if let Some(g) = sim.mob_ext_mut::<GhastExt>(i) {
            g.float_duration = fd;
        }
    }

    /// `travel`: `travelFlying(input, 0.02F)`.
    fn travel(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        sim.travel_flying(i, input, 0.02, 0.02, 0.02);
        true
    }

    fn checks_fall_damage(&self) -> bool {
        false
    }

    fn on_climbable(&self, _sim: &Sim, _i: usize) -> Option<bool> {
        Some(false)
    }

    /// `Ghast.hurtServer`: a fireball a player sent back is a thousand damage.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let direct_fireball = src
            .direct
            .and_then(|u| sim.index_of(u))
            .is_some_and(|j| matches!(sim.entities[j].kind, EntityKind::LargeFireball { .. }));
        let by_player = src.causing.and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_player(j));
        if direct_fireball && by_player {
            // `isInvulnerableTo` lets a reflected fireball through; the simulator's players do
            // not hit fireballs, so this never comes about.
            sim.living_hurt_server(i, src, 1000.0);
            return true;
        }
        sim.living_hurt_server(i, src, amount)
    }
}

// The goals.

/// `Ghast.RandomFloatAroundGoal`: when it wants nowhere or somewhere very near or far, a new
/// point up to 16 blocks off on each axis.
#[derive(Clone, Debug)]
pub struct RandomFloatAroundGoal {
    pub distance_to_blocks: i32,
}

impl RandomFloatAroundGoal {
    /// `chooseRandomPosition`.
    fn choose(sim: &mut Sim, me: usize, center: [f64; 3]) -> [f64; 3] {
        let r = &mut sim.entities[me].random;
        // RANDOM: `center.x() + (random.nextFloat() * 2.0F - 1.0F) * 16.0F`, then y, then z.
        let x = center[0] + ((r.next_float() * 2.0 - 1.0) * 16.0) as f64;
        let y = center[1] + ((r.next_float() * 2.0 - 1.0) * 16.0) as f64;
        let z = center[2] + ((r.next_float() * 2.0 - 1.0) * 16.0) as f64;
        [x, y, z]
    }

    /// `isGoodTarget`: anything goes with no distance; else an air block with a non-air block
    /// within the distance along some axis.
    fn good(sim: &Sim, t: [f64; 3], distance: i32) -> bool {
        if distance <= 0 {
            return true;
        }
        let p = crate::path::containing(t[0], t[1], t[2]);
        if !sim.is_air(sim.get(p)) {
            return false;
        }
        for d in rdk_core::Dir::ALL {
            for k in 1..distance {
                if !sim.is_air(sim.get(p.offset_n(d, k))) {
                    return true;
                }
            }
        }
        false
    }

    /// `getSuitableFlyToPosition`.
    pub(crate) fn suitable_fly_to_position(sim: &mut Sim, me: usize, distance: i32) -> [f64; 3] {
        let center = sim.entities[me].pos;
        let mut result = None;
        for _ in 0..64 {
            let t = RandomFloatAroundGoal::choose(sim, me, center);
            // `chooseRandomPositionWithRestriction`: none outside the home.
            let p = crate::path::containing(t[0], t[1], t[2]);
            result = (!(sim.mob(me).home_radius != -1 && !sim.mob_within_home(me, p))).then_some(t);
            if let Some(r) = result
                && RandomFloatAroundGoal::good(sim, r, distance)
            {
                return r;
            }
        }
        let mut r = match result {
            Some(r) => r,
            None => RandomFloatAroundGoal::choose(sim, me, center),
        };
        let p = crate::path::containing(r[0], r[1], r[2]);
        let height = sim.motion_blocking_height(p.x, p.z);
        if height < p.y && height > MIN_Y {
            let y = sim.entities[me].pos[1];
            r[1] = y - (y - r[1]).abs();
        }
        r
    }
}

impl Goal for RandomFloatAroundGoal {
    goal_basics!("RandomFloatAroundGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let mc = &sim.mob(me).move_control;
        if !mc.has_wanted() {
            return true;
        }
        let p = sim.entities[me].pos;
        let (xd, yd, zd) = (mc.wanted[0] - p[0], mc.wanted[1] - p[1], mc.wanted[2] - p[2]);
        let dd = xd * xd + yd * yd + zd * zd;
        !(1.0..=3600.0).contains(&dd)
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let r = RandomFloatAroundGoal::suitable_fly_to_position(sim, me, self.distance_to_blocks);
        sim.mob_mut(me).move_control.set_wanted_position(r[0], r[1], r[2], 1.0);
    }
}

/// `Ghast.GhastLookGoal`: faces the way it drifts, or its target.
#[derive(Clone, Debug)]
pub struct GhastLookGoal;

impl Goal for GhastLookGoal {
    goal_basics!("GhastLookGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK
    }

    fn can_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        true
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        sim.face_movement_direction(me);
    }
}

/// `Ghast.GhastShootFireballGoal`: with its target in sight within 64 blocks it charges for 20
/// ticks, shoots, and waits 40 more; out of sight the charge runs back down.
#[derive(Clone, Debug)]
pub struct GhastShootFireballGoal {
    pub charge_time: i32,
}

impl Goal for GhastShootFireballGoal {
    goal_basics!("GhastShootFireballGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob(me).target.is_some()
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.charge_time = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(g) = sim.mob_ext_mut::<GhastExt>(me) {
            g.charging = false;
        }
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        if sim.dist_sqr_between(t, me) < 4096.0 && sim.mob_has_line_of_sight(me, t) {
            self.charge_time += 1;
            // At 10 the warning sound (level event 1015), at 20 the shot's (1016): sounds only.
            if self.charge_time == 20 {
                sim.ghast_shoot(me, t);
                self.charge_time = -40;
            }
        } else if self.charge_time > 0 {
            self.charge_time -= 1;
        }
        let charging = self.charge_time > 10;
        if let Some(g) = sim.mob_ext_mut::<GhastExt>(me) {
            g.charging = charging;
        }
    }
}
