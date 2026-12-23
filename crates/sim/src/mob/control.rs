//! The controls `Mob.serverAiStep` ticks last: `MoveControl` (and `FlyingMoveControl`,
//! `SmoothSwimmingMoveControl`), `LookControl` (and `SmoothSwimmingLookControl`),
//! `JumpControl`, and `BodyRotationControl`, which `Mob.tickHeadTurn` runs in place of
//! `LivingEntity.tickHeadTurn`.
//!
//! Goals and behaviors set what the controls want (`set_look_at`, `set_wanted_position`,
//! `jump`); the controls turn that into the mob's rotations and its `travel` input.

use super::util::{atan2, clamp, cos, rotate_if_necessary, rotate_towards, sin, wrap_degrees, yaw_toward};
use crate::Sim;
use crate::entity::CollCtx;
use rdk_core::Pos;

/// Which move control the mob made (`Mob.moveControl`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MoveKind {
    /// `MoveControl`.
    Default,
    /// `FlyingMoveControl(mob, maxTurn, hoversInPlace)`.
    Flying { max_turn: i32, hovers_in_place: bool },
    /// `SmoothSwimmingMoveControl(mob, maxTurnX, maxTurnY, inWaterSpeedModifier,
    /// outsideWaterSpeedModifier, applyGravity)`.
    SmoothSwimming { max_turn_x: i32, max_turn_y: i32, in_water_speed: f32, outside_water_speed: f32, gravity: bool },
    /// A mob's own move control: [`MobKind::custom_move_tick`](super::MobKind::custom_move_tick)
    /// runs it, with this state to keep.
    Custom,
}

/// `MoveControl.Operation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Operation {
    #[default]
    Wait,
    MoveTo,
    Strafe,
    Jumping,
}

/// `MoveControl`'s state.
#[derive(Clone, Debug)]
pub struct MoveControl {
    pub kind: MoveKind,
    pub wanted: [f64; 3],
    pub speed_modifier: f64,
    pub strafe_forwards: f32,
    pub strafe_right: f32,
    pub operation: Operation,
}

impl MoveControl {
    pub fn new(kind: MoveKind) -> MoveControl {
        MoveControl {
            kind,
            wanted: [0.0; 3],
            speed_modifier: 0.0,
            strafe_forwards: 0.0,
            strafe_right: 0.0,
            operation: Operation::Wait,
        }
    }

    /// `hasWanted`.
    pub fn has_wanted(&self) -> bool {
        self.operation == Operation::MoveTo
    }

    /// `setWantedPosition`.
    pub fn set_wanted_position(&mut self, x: f64, y: f64, z: f64, speed: f64) {
        self.wanted = [x, y, z];
        self.speed_modifier = speed;
        if self.operation != Operation::Jumping {
            self.operation = Operation::MoveTo;
        }
    }

    /// `strafe`.
    pub fn strafe(&mut self, forwards: f32, right: f32) {
        self.operation = Operation::Strafe;
        self.strafe_forwards = forwards;
        self.strafe_right = right;
        self.speed_modifier = 0.25;
    }

    /// `setWait`.
    pub fn set_wait(&mut self) {
        self.operation = Operation::Wait;
    }
}

/// Which look control the mob made (`Mob.lookControl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookKind {
    /// `LookControl`; `reset_x_rot` is `resetXRotOnTick`, false for a few mobs that override it.
    Default { reset_x_rot: bool },
    /// `SmoothSwimmingLookControl(mob, maxYRotFromCenter)`.
    SmoothSwimming { max_y_rot_from_center: i32 },
    /// A mob's own: [`MobKind::custom_look_tick`](super::MobKind::custom_look_tick) runs it.
    Custom,
}

/// `LookControl`'s state.
#[derive(Clone, Debug)]
pub struct LookControl {
    pub kind: LookKind,
    pub y_max_rot_speed: f32,
    pub x_max_rot_angle: f32,
    pub look_at_cooldown: i32,
    pub wanted: [f64; 3],
}

impl LookControl {
    pub fn new(kind: LookKind) -> LookControl {
        LookControl { kind, y_max_rot_speed: 0.0, x_max_rot_angle: 0.0, look_at_cooldown: 0, wanted: [0.0; 3] }
    }

    /// `setLookAt(x, y, z, yMaxRotSpeed, xMaxRotAngle)`.
    pub fn set_look_at(&mut self, at: [f64; 3], y_max_rot_speed: f32, x_max_rot_angle: f32) {
        self.wanted = at;
        self.y_max_rot_speed = y_max_rot_speed;
        self.x_max_rot_angle = x_max_rot_angle;
        self.look_at_cooldown = 2;
    }

    /// `isLookingAtTarget`.
    pub fn is_looking_at_target(&self) -> bool {
        self.look_at_cooldown > 0
    }
}

/// `BodyRotationControl`'s state.
#[derive(Clone, Debug, Default)]
pub struct BodyRotationControl {
    pub head_stable_time: i32,
    pub last_stable_y_head_rot: f32,
}

/// `MoveControl.rotlerp`: turns by at most `max`, kept within 0 to 360.
pub(crate) fn rotlerp(a: f32, b: f32, max: f32) -> f32 {
    let mut diff = wrap_degrees(b - a);
    if diff > max {
        diff = max;
    }
    if diff < -max {
        diff = -max;
    }
    let mut result = a + diff;
    if result < 0.0 {
        result += 360.0;
    } else if result > 360.0 {
        result -= 360.0;
    }
    result
}

/// `Mob.rotlerp` (used by `lookAt`), which does not wrap the result.
pub(crate) fn rotlerp_plain(a: f32, b: f32, max: f32) -> f32 {
    let mut diff = wrap_degrees(b - a);
    if diff > max {
        diff = max;
    }
    if diff < -max {
        diff = -max;
    }
    a + diff
}

/// `CollisionContext.empty()`.
pub(crate) fn empty_ctx() -> CollCtx {
    CollCtx { bottom: f64::INFINITY, falling_block: false, fall_distance: 0.0, who: None, walks_on_snow: false, stands_on_lava: false, ignored: [None; 2] }
}

impl Sim {
    /// `Mob.setSpeed`: the speed, and `zza` too.
    pub fn mob_set_speed(&mut self, i: usize, speed: f32) {
        let l = self.living_mut(i);
        l.speed = speed;
        l.zza = speed;
    }

    /// `JumpControl.jump`.
    pub fn mob_jump(&mut self, i: usize) {
        self.mob_mut(i).jump = true;
    }

    /// `LookControl.setLookAt(Entity)`: at the entity's eyes, at the mob's own head speeds.
    pub fn mob_look_at_entity(&mut self, i: usize, j: usize) {
        let (y, x) = (self.mob_head_rot_speed(i), self.mob_max_head_x_rot(i));
        self.mob_look_at_entity_with(i, j, y, x);
    }

    /// `LookControl.setLookAt(Entity, yMaxRotSpeed, xMaxRotAngle)`.
    pub fn mob_look_at_entity_with(&mut self, i: usize, j: usize, y_speed: f32, x_angle: f32) {
        let e = &self.entities[j];
        let at = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
        self.mob_mut(i).look.set_look_at(at, y_speed, x_angle);
    }

    /// `LookControl.setLookAt(x, y, z)`: at the mob's own head speeds.
    pub fn mob_look_at(&mut self, i: usize, at: [f64; 3]) {
        let (y, x) = (self.mob_head_rot_speed(i), self.mob_max_head_x_rot(i));
        self.mob_mut(i).look.set_look_at(at, y, x);
    }

    /// `MoveControl.tick` of whichever kind the mob has.
    pub(crate) fn move_control_tick(&mut self, i: usize) {
        match self.mob(i).move_control.kind {
            MoveKind::Default => self.default_move_tick(i),
            MoveKind::Flying { max_turn, hovers_in_place } => self.flying_move_tick(i, max_turn, hovers_in_place),
            MoveKind::SmoothSwimming { max_turn_x, max_turn_y, in_water_speed, outside_water_speed, gravity } => {
                self.smooth_swimming_move_tick(i, max_turn_x, max_turn_y, in_water_speed, outside_water_speed, gravity)
            }
            MoveKind::Custom => {
                let kind = self.mob_kind(i);
                kind.custom_move_tick(self, i);
            }
        }
    }

    fn movement_speed(&self, i: usize) -> f64 {
        self.living(i).attributes.value("minecraft:movement_speed")
    }

    /// `MoveControl.tick`.
    pub fn default_move_tick(&mut self, i: usize) {
        let mc = self.mob(i).move_control.clone();
        match mc.operation {
            Operation::Strafe => {
                let speed = self.movement_speed(i) as f32;
                let speed_modified = mc.speed_modifier as f32 * speed;
                let mut xa = mc.strafe_forwards;
                let mut za = mc.strafe_right;
                let mut dist = (xa * xa + za * za).sqrt();
                if dist < 1.0 {
                    dist = 1.0;
                }
                dist = speed_modified / dist;
                xa *= dist;
                za *= dist;
                let y_rot = self.living(i).y_rot;
                let s = sin((y_rot * (std::f32::consts::PI / 180.0)) as f64);
                let c = cos((y_rot * (std::f32::consts::PI / 180.0)) as f64);
                let dx = xa * c - za * s;
                let dz = za * c + xa * s;
                if !self.move_is_walkable(i, dx, dz) {
                    let m = self.mob_mut(i);
                    m.move_control.strafe_forwards = 1.0;
                    m.move_control.strafe_right = 0.0;
                }
                self.mob_set_speed(i, speed_modified);
                let (f, r) = (self.mob(i).move_control.strafe_forwards, self.mob(i).move_control.strafe_right);
                let l = self.living_mut(i);
                l.zza = f;
                l.xxa = r;
                self.mob_mut(i).move_control.operation = Operation::Wait;
            }
            Operation::MoveTo => {
                self.mob_mut(i).move_control.operation = Operation::Wait;
                let pos = self.entities[i].pos;
                let xd = mc.wanted[0] - pos[0];
                let zd = mc.wanted[2] - pos[2];
                let yd = mc.wanted[1] - pos[1];
                let dd = xd * xd + yd * yd + zd * zd;
                if dd < 2.5000003E-7f32 as f64 {
                    self.living_mut(i).zza = 0.0;
                    return;
                }
                let y_rot_d = yaw_toward(xd, zd);
                if !self.mob(i).override_look_control {
                    let l = self.living_mut(i);
                    l.y_rot = rotlerp(l.y_rot, y_rot_d, 90.0);
                }
                let speed = (mc.speed_modifier * self.movement_speed(i)) as f32;
                self.mob_set_speed(i, speed);
                let p = self.entities[i].block_pos();
                let s = self.get(p);
                let shape = self.collision_boxes(s, p, &empty_ctx());
                let width = self.entities[i].size().0;
                let up = self.max_up_step(i) as f64;
                let info = self.p.info(s);
                let top = shape.iter().map(|b| b[4]).fold(f64::NEG_INFINITY, f64::max);
                let climb = yd > up && xd * xd + zd * zd < 1.0f32.max(width) as f64
                    || !shape.is_empty()
                        && pos[1] < top + p.y as f64
                        && !info.has_tag("minecraft:doors")
                        && !info.has_tag("minecraft:fences");
                if climb {
                    self.mob_jump(i);
                    self.mob_mut(i).move_control.operation = Operation::Jumping;
                }
            }
            Operation::Jumping => {
                let speed = (mc.speed_modifier * self.movement_speed(i)) as f32;
                self.mob_set_speed(i, speed);
                // `isAffectedByFluids` is true for every mob.
                if self.entities[i].on_ground || self.in_liquid(i) {
                    self.mob_mut(i).move_control.operation = Operation::Wait;
                }
            }
            Operation::Wait => self.living_mut(i).zza = 0.0,
        }
    }

    /// `MoveControl.isWalkable`: the navigation's evaluator finds the block ahead walkable.
    fn move_is_walkable(&mut self, i: usize, dx: f32, dz: f32) -> bool {
        let e = &self.entities[i];
        let at =
            Pos::new((e.pos[0] + dx as f64).floor() as i32, e.block_pos().y, (e.pos[2] + dz as f64).floor() as i32);
        let pm = self.path_mob(i);
        let Some(nav) = self.mob(i).nav.as_ref() else { return true };
        nav.finder.evaluator.path_type(self, &pm, at) == crate::path::PathType::Walkable
    }

    /// `FlyingMoveControl.tick`.
    fn flying_move_tick(&mut self, i: usize, max_turn: i32, hovers: bool) {
        let mc = self.mob(i).move_control.clone();
        if mc.operation == Operation::MoveTo {
            self.mob_mut(i).move_control.operation = Operation::Wait;
            self.living_mut(i).no_gravity = true;
            let pos = self.entities[i].pos;
            let xd = mc.wanted[0] - pos[0];
            let yd = mc.wanted[1] - pos[1];
            let zd = mc.wanted[2] - pos[2];
            let dd = xd * xd + yd * yd + zd * zd;
            if dd < 2.5000003E-7f32 as f64 {
                let l = self.living_mut(i);
                l.yya = 0.0;
                l.zza = 0.0;
                return;
            }
            let y_rot_d = yaw_toward(xd, zd);
            let l = self.living_mut(i);
            l.y_rot = rotlerp(l.y_rot, y_rot_d, 90.0);
            let attr = if self.entities[i].on_ground { "minecraft:movement_speed" } else { "minecraft:flying_speed" };
            let speed = (mc.speed_modifier * self.living(i).attributes.value(attr)) as f32;
            self.mob_set_speed(i, speed);
            let sd = (xd * xd + zd * zd).sqrt();
            if yd.abs() > 1.0E-5f32 as f64 || sd.abs() > 1.0E-5f32 as f64 {
                let x_rot_d = -(atan2(yd, sd) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32;
                let l = self.living_mut(i);
                l.x_rot = rotlerp(l.x_rot, x_rot_d, max_turn as f32);
                l.yya = if yd > 0.0 { speed } else { -speed };
            }
        } else {
            let l = self.living_mut(i);
            if !hovers {
                l.no_gravity = false;
            }
            l.yya = 0.0;
            l.zza = 0.0;
        }
    }

    /// `SmoothSwimmingMoveControl.tick`.
    pub(crate) fn smooth_swimming_move_tick(
        &mut self,
        i: usize,
        max_turn_x: i32,
        max_turn_y: i32,
        in_water_speed: f32,
        outside_water_speed: f32,
        gravity: bool,
    ) {
        if gravity && self.is_in_water(i) {
            self.entities[i].vel[1] += 0.005;
        }
        let mc = self.mob(i).move_control.clone();
        let done = self.mob_nav_done(i);
        if mc.operation == Operation::MoveTo && !done {
            let pos = self.entities[i].pos;
            let xd = mc.wanted[0] - pos[0];
            let yd = mc.wanted[1] - pos[1];
            let zd = mc.wanted[2] - pos[2];
            let dd = xd * xd + yd * yd + zd * zd;
            if dd < 2.5000003E-7f32 as f64 {
                self.living_mut(i).zza = 0.0;
                return;
            }
            let y_rot_d = yaw_toward(xd, zd);
            let l = self.living_mut(i);
            l.y_rot = rotlerp(l.y_rot, y_rot_d, max_turn_y as f32);
            l.y_body_rot = l.y_rot;
            l.y_head_rot = l.y_rot;
            let speed = (mc.speed_modifier * self.movement_speed(i)) as f32;
            if self.is_in_water(i) {
                self.mob_set_speed(i, speed * in_water_speed);
                let sq = (xd * xd + zd * zd).sqrt();
                if yd.abs() > 1.0E-5f32 as f64 || sq.abs() > 1.0E-5f32 as f64 {
                    let x_rot_d = -((atan2(yd, sq) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32);
                    let x_rot_d = clamp(wrap_degrees(x_rot_d), -(max_turn_x as f32), max_turn_x as f32);
                    let l = self.living_mut(i);
                    l.x_rot = rotate_towards(l.x_rot, x_rot_d, 5.0);
                }
                let x_rot = self.living(i).x_rot;
                let c = cos((x_rot * (std::f32::consts::PI / 180.0)) as f64);
                let s = sin((x_rot * (std::f32::consts::PI / 180.0)) as f64);
                let l = self.living_mut(i);
                l.zza = c * speed;
                l.yya = -s * speed;
            } else {
                let left = wrap_degrees(self.living(i).y_rot - y_rot_d).abs();
                let factor = 1.0 - clamp((left - 10.0) / 50.0, 0.0, 1.0);
                self.mob_set_speed(i, speed * outside_water_speed * factor);
            }
        } else {
            self.mob_set_speed(i, 0.0);
            let l = self.living_mut(i);
            l.xxa = 0.0;
            l.yya = 0.0;
            l.zza = 0.0;
        }
    }

    /// `LookControl.tick` of whichever kind the mob has.
    pub(crate) fn look_control_tick(&mut self, i: usize) {
        match self.mob(i).look.kind {
            LookKind::Default { reset_x_rot } => self.default_look_tick(i, reset_x_rot),
            LookKind::SmoothSwimming { max_y_rot_from_center } => {
                self.smooth_swimming_look_tick(i, max_y_rot_from_center)
            }
            LookKind::Custom => {
                let kind = self.mob_kind(i);
                kind.custom_look_tick(self, i);
            }
        }
    }

    /// `LookControl.getYRotD`.
    pub(crate) fn look_y_rot_d(&self, i: usize) -> Option<f32> {
        let w = self.mob(i).look.wanted;
        let p = self.entities[i].pos;
        let (xd, zd) = (w[0] - p[0], w[2] - p[2]);
        if !(zd.abs() > 1.0E-5f32 as f64) && !(xd.abs() > 1.0E-5f32 as f64) {
            return None;
        }
        Some(yaw_toward(xd, zd))
    }

    /// `LookControl.getXRotD`.
    pub(crate) fn look_x_rot_d(&self, i: usize) -> Option<f32> {
        let w = self.mob(i).look.wanted;
        let e = &self.entities[i];
        let p = e.pos;
        let xd = w[0] - p[0];
        let yd = w[1] - (p[1] + e.eye_height() as f64);
        let zd = w[2] - p[2];
        let sd = (xd * xd + zd * zd).sqrt();
        if !(yd.abs() > 1.0E-5f32 as f64) && !(sd.abs() > 1.0E-5f32 as f64) {
            return None;
        }
        Some((-(atan2(yd, sd) * 180.0f32 as f64 / std::f32::consts::PI as f64)) as f32)
    }

    /// `LookControl.tick`.
    pub fn default_look_tick(&mut self, i: usize, reset_x_rot: bool) {
        if reset_x_rot {
            self.living_mut(i).x_rot = 0.0;
        }
        let lc = self.mob(i).look.clone();
        if lc.look_at_cooldown > 0 {
            self.mob_mut(i).look.look_at_cooldown -= 1;
            if let Some(y) = self.look_y_rot_d(i) {
                let l = self.living_mut(i);
                l.y_head_rot = rotate_towards(l.y_head_rot, y, lc.y_max_rot_speed);
            }
            if let Some(x) = self.look_x_rot_d(i) {
                let l = self.living_mut(i);
                l.x_rot = rotate_towards(l.x_rot, x, lc.x_max_rot_angle);
            }
        } else {
            let l = self.living_mut(i);
            l.y_head_rot = rotate_towards(l.y_head_rot, l.y_body_rot, 10.0);
        }
        // `clampHeadRotationToBody`, through `setYHeadRot`.
        if !self.mob_nav_done(i) {
            let max = self.mob_max_head_y_rot(i);
            let l = self.living(i);
            let head = rotate_if_necessary(l.y_head_rot, l.y_body_rot, max);
            self.mob_set_y_head_rot(i, head);
        }
    }

    /// `SmoothSwimmingLookControl.tick`.
    pub(crate) fn smooth_swimming_look_tick(&mut self, i: usize, max_from_center: i32) {
        let lc = self.mob(i).look.clone();
        if lc.look_at_cooldown > 0 {
            self.mob_mut(i).look.look_at_cooldown -= 1;
            if let Some(y) = self.look_y_rot_d(i) {
                let l = self.living_mut(i);
                l.y_head_rot = rotate_towards(l.y_head_rot, y + 20.0, lc.y_max_rot_speed);
            }
            if let Some(x) = self.look_x_rot_d(i) {
                let l = self.living_mut(i);
                l.x_rot = rotate_towards(l.x_rot, x + 10.0, lc.x_max_rot_angle);
            }
        } else {
            if self.mob_nav_done(i) {
                let l = self.living_mut(i);
                l.x_rot = rotate_towards(l.x_rot, 0.0, 5.0);
            }
            let l = self.living_mut(i);
            l.y_head_rot = rotate_towards(l.y_head_rot, l.y_body_rot, lc.y_max_rot_speed);
        }
        let l = self.living_mut(i);
        let diff = wrap_degrees(l.y_head_rot - l.y_body_rot);
        if diff < -(max_from_center as f32) {
            l.y_body_rot -= 4.0;
        } else if diff > max_from_center as f32 {
            l.y_body_rot += 4.0;
        }
    }

    /// `jumpControl.tick` of whichever kind the mob has.
    pub(crate) fn jump_control_tick(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        kind.jump_control_tick(self, i);
    }

    /// `JumpControl.tick`.
    pub fn default_jump_control_tick(&mut self, i: usize) {
        let jump = std::mem::take(&mut self.mob_mut(i).jump);
        self.living_mut(i).jumping = jump;
    }

    /// `BodyRotationControl.clientTick`, which `Mob.tickHeadTurn` runs.
    pub fn body_rotation_tick(&mut self, i: usize) {
        let e = &self.entities[i];
        let (xd, zd) = (e.pos[0] - e.old_pos[0], e.pos[2] - e.old_pos[2]);
        let moving = xd * xd + zd * zd > 2.5000003E-7f32 as f64;
        let max = self.mob_max_head_y_rot(i);
        if moving {
            let l = self.living_mut(i);
            l.y_body_rot = l.y_rot;
            l.y_head_rot = rotate_if_necessary(l.y_head_rot, l.y_body_rot, max);
            let head = l.y_head_rot;
            let b = &mut self.mob_mut(i).body;
            b.last_stable_y_head_rot = head;
            b.head_stable_time = 0;
            return;
        }
        // `notCarryingMobPassengers`.
        let first = self.entities[i].passengers.first().copied();
        if first.and_then(|p| self.index_of(p)).is_some_and(|j| self.is_mob(j)) {
            return;
        }
        let head = self.living(i).y_head_rot;
        let b = self.mob(i).body.clone();
        if (head - b.last_stable_y_head_rot).abs() > 15.0 {
            let m = self.mob_mut(i);
            m.body.head_stable_time = 0;
            m.body.last_stable_y_head_rot = head;
            let l = self.living_mut(i);
            l.y_body_rot = rotate_if_necessary(l.y_body_rot, l.y_head_rot, max);
        } else {
            self.mob_mut(i).body.head_stable_time += 1;
            let t = self.mob(i).body.head_stable_time;
            if t > 10 {
                let since = t - 10;
                let fraction = clamp(since as f32 / 10.0, 0.0, 1.0);
                let remaining = max * (1.0 - fraction);
                let l = self.living_mut(i);
                l.y_body_rot = rotate_if_necessary(l.y_body_rot, l.y_head_rot, remaining);
            }
        }
    }

    /// `Mob.lookAt(entity, yMax, xMax)`: turns the whole mob, not just its head.
    pub fn mob_turn_to(&mut self, i: usize, j: usize, y_max: f32, x_max: f32) {
        let (a, b) = (&self.entities[i], &self.entities[j]);
        let xd = b.pos[0] - a.pos[0];
        let zd = b.pos[2] - a.pos[2];
        let my_eye = a.pos[1] + a.eye_height() as f64;
        let yd = if self.is_living(j) {
            b.pos[1] + b.eye_height() as f64 - my_eye
        } else {
            let bb = b.aabb();
            (bb[1] + bb[4]) / 2.0 - my_eye
        };
        let sd = (xd * xd + zd * zd).sqrt();
        let y_rot_d = yaw_toward(xd, zd);
        let x_rot_d = (-(atan2(yd, sd) * 180.0f32 as f64 / std::f32::consts::PI as f64)) as f32;
        let l = self.living_mut(i);
        l.x_rot = rotlerp_plain(l.x_rot, x_rot_d, x_max);
        l.y_rot = rotlerp_plain(l.y_rot, y_rot_d, y_max);
    }

    /// `Mob.clampHeadRotationToBody`.
    pub fn mob_clamp_head_to_body(&mut self, i: usize) {
        let limit = self.mob_max_head_y_rot(i);
        let l = self.living_mut(i);
        let head = l.y_head_rot;
        let delta = wrap_degrees(l.y_body_rot - head);
        let target = clamp(wrap_degrees(l.y_body_rot - head), -limit, limit);
        l.y_head_rot = head + delta - target;
    }
}
