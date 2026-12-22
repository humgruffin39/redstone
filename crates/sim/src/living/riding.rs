//! Riding, for every entity: `Entity.startRiding`, `stopRiding` and `removeVehicle`,
//! `ejectPassengers`, `rideTick` and `positionRider` with the entity attachment points, and the
//! dismount places of `LivingEntity.dismountVehicle` with `AbstractBoat` and `AbstractMinecart`'s
//! own `getDismountLocationForPassenger`. Passengers tick right after their vehicle, as
//! `ServerLevel.tickNonPassenger` and `tickPassenger` do.

use super::type_info;
use crate::Sim;
use crate::entity::{Aabb, EntityKind, cell};
use crate::placing::{cos, sin};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::{Dir, Pos};

/// `Vec3.yRot(radians)`, with the game's table sine and cosine.
pub(crate) fn y_rot_vec(v: [f64; 3], radians: f32) -> [f64; 3] {
    let c = cos(radians as f64) as f64;
    let s = sin(radians as f64) as f64;
    [v[0] * c + v[2] * s, v[1], v[2] * c - v[0] * s]
}

/// `EntityAttachments.transformPoint`.
fn transform(v: [f64; 3], rot_y: f32) -> [f64; 3] {
    y_rot_vec(v, -rot_y * (std::f32::consts::PI / 180.0))
}

/// `Direction.fromYRot`.
fn dir_from_y_rot(y_rot: f32) -> Dir {
    match ((y_rot as f64 / 90.0 + 0.5).floor() as i32) & 3 {
        0 => Dir::South,
        1 => Dir::West,
        2 => Dir::North,
        _ => Dir::East,
    }
}

impl Sim {
    /// The index of entity `uid`, removed or not, while it is still in the list.
    pub(crate) fn find_entity(&self, uid: u64) -> Option<usize> {
        self.entities.iter().position(|e| e.uid == uid)
    }

    /// `getYRot` of any entity.
    pub(crate) fn entity_y_rot(&self, i: usize) -> f32 {
        match &self.entities[i].kind {
            EntityKind::Living(l) => l.y_rot,
            EntityKind::Boat(b) => b.y_rot,
            EntityKind::Minecart(c) => c.y_rot,
            _ => 0.0,
        }
    }

    /// `Entity.startRiding(vehicle, force, true)`.
    pub(crate) fn entity_start_riding(&mut self, p: usize, v: usize, force: bool) -> bool {
        self.entity_start_riding_with(p, v, force, true)
    }

    /// `Entity.startRiding(vehicle, force, sendEventAndTriggers)`.
    pub(crate) fn entity_start_riding_with(&mut self, p: usize, v: usize, force: bool, send_event: bool) -> bool {
        // A mob type's own `startRiding` may pick another vehicle first.
        let v = if self.is_mob(p) { self.mob_kind(p).vehicle_to_ride(self, p, v) } else { v };
        let vuid = self.entities[v].uid;
        if p == v || self.entities[p].vehicle == Some(vuid) {
            return false;
        }
        // No riding a vehicle that rides this, at any depth.
        let puid = self.entities[p].uid;
        let mut k = v;
        while let Some(up) = self.entities[k].vehicle {
            if up == puid {
                return false;
            }
            match self.find_entity(up) {
                Some(j) => k = j,
                None => break,
            }
        }
        // `canRide`: nobody here sneaks.
        let can_ride = self.entities[p].boarding_cooldown <= 0 && (!self.is_mob(p) || self.mob_kind(p).can_ride());
        if !force && !(can_ride && self.can_add_passenger(v, p)) {
            return false;
        }
        if self.entities[p].vehicle.is_some() {
            self.entity_stop_riding(p);
        }
        self.entities[p].vehicle = Some(vuid);
        // `Entity.addPassenger`: a player takes the front seat from a non-player.
        let player = self.is_player(p);
        let first = self.entities[v].passengers.first().and_then(|&u| self.find_entity(u));
        if player && first.is_some_and(|j| !self.is_player(j)) {
            self.entities[v].passengers.insert(0, puid);
        } else {
            self.entities[v].passengers.push(puid);
        }
        if self.is_mob(v) {
            self.mob_kind(v).after_add_passenger(self, v);
        }
        let at = self.entities[v].pos;
        if send_event {
            self.game_event(GameEvent::EntityMount, at, Context::of(Some(Source::Entity(puid)), None));
        }
        // `ServerPlayer.startRiding` seats the player before the next passenger tick.
        if player {
            self.position_rider(v, p);
        }
        true
    }

    /// `canAddPassenger`: a boat takes two (a chest boat one) unless its eyes are under water;
    /// a mob as its type says; anything else one.
    pub(crate) fn can_add_passenger(&self, v: usize, p: usize) -> bool {
        let e = &self.entities[v];
        match &e.kind {
            EntityKind::Boat(b) => e.passengers.len() < crate::boat::max_passengers(&b.id) && !e.eye_in_water,
            EntityKind::Living(l) if l.mob.is_some() => self.mob_kind(v).can_add_passenger(self, v, p),
            _ => e.passengers.is_empty(),
        }
    }

    /// `stopRiding`, and `LivingEntity.stopRiding`, which then puts it down beside the vehicle.
    pub(crate) fn entity_stop_riding(&mut self, i: usize) {
        let Some(old) = self.remove_vehicle(i) else { return };
        if self.is_living(i) {
            self.dismount_vehicle(i, old);
        }
    }

    /// `removeVehicle`: off the vehicle, with a cooldown before boarding again and an
    /// `entity_dismount` vibration where the vehicle is.
    fn remove_vehicle(&mut self, i: usize) -> Option<usize> {
        let vuid = self.entities[i].vehicle.take()?;
        let v = self.find_entity(vuid)?;
        let uid = self.entities[i].uid;
        self.entities[v].passengers.retain(|&u| u != uid);
        self.entities[i].boarding_cooldown = 60;
        if self.is_mob(v) {
            self.mob_kind(v).after_remove_passenger(self, v);
        }
        // The removal reason is null, or one that destroys (`KILLED`, `DISCARDED`).
        let at = self.entities[v].pos;
        self.game_event(GameEvent::EntityDismount, at, Context::of(Some(Source::Entity(uid)), None));
        Some(v)
    }

    /// `ejectPassengers`: the last one gets off first.
    pub(crate) fn eject_passengers(&mut self, v: usize) {
        let passengers = self.entities[v].passengers.clone();
        for uid in passengers.into_iter().rev() {
            if let Some(p) = self.find_entity(uid) {
                self.entity_stop_riding(p);
            }
        }
    }

    /// `LivingEntity.dismountVehicle`.
    fn dismount_vehicle(&mut self, i: usize, v: usize) {
        let target = if !self.entities[i].alive {
            self.entities[i].pos
        } else if self.entities[v].alive
            && !self.p.info(self.get(self.entities[v].block_pos())).has_tag("minecraft:portals")
        {
            self.dismount_location(v, i)
        } else {
            let (p, w) = (self.entities[i].pos, self.entities[v].pos);
            let (wd, ht) = self.entities[i].size();
            let at = [p[0], p[1].max(w[1]), p[2]];
            if wd <= 4.0 && ht <= 4.0 {
                let half = ht as f64 / 2.0;
                let (wd, ht) = (wd as f64, ht as f64);
                let c = [at[0], at[1] + half, at[2]];
                let r = wd / 2.0;
                let allowed = [c[0] - r, c[1] - half, c[2] - r, c[0] + r, c[1] + half, c[2] + r];
                self.find_free_position(i, &allowed, c, wd, ht, wd).map_or(at, |f| [f[0], f[1] - half, f[2]])
            } else {
                at
            }
        };
        // `dismountTo`: `teleportTo`, which brings its own passengers along.
        self.set_entity_pos(i, target);
        self.teleport_passengers(i);
    }

    /// `Entity.teleportPassengers`.
    fn teleport_passengers(&mut self, i: usize) {
        let passengers = self.entities[i].passengers.clone();
        for uid in passengers {
            if let Some(p) = self.find_entity(uid) {
                self.position_rider(i, p);
                self.teleport_passengers(p);
            }
        }
    }

    /// `getDismountLocationForPassenger` of the vehicle.
    fn dismount_location(&self, v: usize, p: usize) -> [f64; 3] {
        if self.is_mob(v)
            && let Some(at) = self.mob_kind(v).dismount_location(self, v, p)
        {
            return at;
        }
        match &self.entities[v].kind {
            EntityKind::Boat(_) => self.boat_dismount(v, p),
            EntityKind::Minecart(c) => self.minecart_dismount(v, p, c.flipped, c.y_rot),
            _ => self.default_dismount(v),
        }
    }

    /// `Entity.getDismountLocationForPassenger`: on top of the vehicle.
    fn default_dismount(&self, v: usize) -> [f64; 3] {
        let e = &self.entities[v];
        [e.pos[0], e.aabb()[4], e.pos[2]]
    }

    /// `Entity.getCollisionHorizontalEscapeVector`.
    pub(crate) fn escape_vector(collider_width: f64, colliding_width: f64, deg: f32) -> [f64; 3] {
        let distance = (collider_width + colliding_width + 1.0e-5f32 as f64) / 2.0;
        let rad = deg * (std::f32::consts::PI / 180.0);
        let dx = -(sin(rad as f64) as f64);
        let dz = cos(rad as f64) as f64;
        let scale = dx.abs().max(dz.abs());
        [dx * distance / scale, 0.0, dz * distance / scale]
    }

    /// `DismountHelper.nonClimbableShape`: the collision boxes of a block, none for ladders and
    /// open trapdoors.
    pub(super) fn non_climbable_shape(&self, pos: Pos) -> Vec<Aabb> {
        let s = self.get(pos);
        let info = self.p.info(s);
        if info.has_tag("minecraft:climbable")
            || info.is_a("TrapDoorBlock") && self.p.data.get(s, "open") == Some("true")
        {
            return Vec::new();
        }
        self.block_shape(pos)
    }

    /// `getCollisionShape(level, pos)` in the empty context, relative to the block.
    pub(crate) fn block_shape(&self, pos: Pos) -> Vec<Aabb> {
        let ctx = crate::entity::CollCtx {
            bottom: f64::MAX,
            falling_block: false,
            fall_distance: 0.0,
            who: None,
            walks_on_snow: false,
            stands_on_lava: false,
        };
        let s = self.get(pos);
        let (fx, fy, fz) = (pos.x as f64, pos.y as f64, pos.z as f64);
        self.collision_boxes(s, pos, &ctx)
            .into_iter()
            .map(|b| [b[0] - fx, b[1] - fy, b[2] - fz, b[3] - fx, b[4] - fy, b[5] - fz])
            .collect()
    }

    /// `BlockGetter.getBlockFloorHeight(shape, below)`.
    pub(crate) fn floor_height(here: &[Aabb], below: impl FnOnce() -> Vec<Aabb>) -> f64 {
        if !here.is_empty() {
            return here.iter().map(|b| b[4]).fold(f64::MIN, f64::max);
        }
        let below = below();
        let floor = below.iter().map(|b| b[4]).fold(f64::NEG_INFINITY, f64::max);
        if floor >= 1.0 { floor - 1.0 } else { f64::NEG_INFINITY }
    }

    /// `DismountHelper.isBlockFloorValid`.
    pub(crate) fn floor_valid(h: f64) -> bool {
        !h.is_infinite() && h < 1.0
    }

    /// `DismountHelper.canDismountTo`: no block collides with the box and it is inside the world
    /// border.
    pub(crate) fn can_dismount_to(&self, p: usize, b: &Aabb) -> bool {
        self.colliders(b, &self.coll_ctx(p)).is_empty() && self.border.contains_box(b)
    }

    /// The passenger's standing box at `at` (`getLocalBoundsForPose(STANDING)`).
    pub(crate) fn standing_box(&self, p: usize, at: [f64; 3]) -> Aabb {
        let (w, h) = self.entities[p].size();
        let r = (w / 2.0) as f64;
        [at[0] - r, at[1], at[2] - r, at[0] + r, at[1] + h as f64, at[2] + r]
    }

    /// `AbstractBoat.getDismountLocationForPassenger`.
    fn boat_dismount(&self, v: usize, p: usize) -> [f64; 3] {
        let e = &self.entities[v];
        let w = (e.size().0 * std::f32::consts::SQRT_2) as f64;
        let d = Self::escape_vector(w, self.entities[p].size().0 as f64, self.entity_y_rot(p));
        let (tx, tz) = (e.pos[0] + d[0], e.pos[2] + d[2]);
        let target = Pos::new(cell(tx), cell(e.aabb()[4]), cell(tz));
        let below = target.below();
        // `isWaterAt`.
        if !self.fluid_at(below).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water) {
            let mut targets = Vec::new();
            let floor = |q: Pos| Self::floor_height(&self.block_shape(q), || self.block_shape(q.below()));
            let tf = floor(target);
            if Self::floor_valid(tf) {
                targets.push([tx, target.y as f64 + tf, tz]);
            }
            let bf = floor(below);
            if Self::floor_valid(bf) {
                targets.push([tx, below.y as f64 + bf, tz]);
            }
            for t in targets {
                if self.can_dismount_to(p, &self.standing_box(p, t)) {
                    return t;
                }
            }
        }
        self.default_dismount(v)
    }

    /// `AbstractMinecart.getDismountLocationForPassenger`, with the old behavior's
    /// `getMotionDirection`.
    fn minecart_dismount(&self, v: usize, p: usize, flipped: bool, y_rot: f32) -> [f64; 3] {
        let facing = dir_from_y_rot(y_rot);
        let forward = if flipped { facing.opposite().clockwise() } else { facing.clockwise() };
        // `DismountHelper.offsetsForDirection`.
        let right = forward.clockwise();
        let left = right.opposite();
        let back = forward.opposite();
        let s = |d: Dir| (d.vec().x, d.vec().z);
        let add = |a: Dir, b: Dir| (s(a).0 + s(b).0, s(a).1 + s(b).1);
        let offsets = [
            s(right),
            s(left),
            add(back, right),
            add(back, left),
            add(forward, right),
            add(forward, left),
            s(back),
            s(forward),
        ];
        let base = self.entities[v].block_pos();
        let (w, h) = self.entities[p].size();
        let reach = (w.min(1.0) / 2.0) as f64;
        // `POSE_DISMOUNT_HEIGHTS` for `STANDING`, the only dismount pose of a living entity.
        for dy in [0, 1, -1] {
            for (ox, oz) in offsets {
                let t = Pos::new(base.x + ox, base.y + dy, base.z + oz);
                let fh = Self::floor_height(&self.non_climbable_shape(t), || self.non_climbable_shape(t.below()));
                if Self::floor_valid(fh) {
                    let at = [t.x as f64 + 0.5, t.y as f64 + fh, t.z as f64 + 0.5];
                    let b = [at[0] - reach, at[1], at[2] - reach, at[0] + reach, at[1] + h as f64, at[2] + reach];
                    if self.can_dismount_to(p, &b) {
                        return at;
                    }
                }
            }
        }
        // The ceiling check above the minecart only chooses a pose.
        self.default_dismount(v)
    }

    /// `getPassengerRidingPosition` plus `getPassengerAttachmentPoint` of the vehicle.
    fn passenger_riding_position(&self, v: usize, p: usize) -> [f64; 3] {
        let e = &self.entities[v];
        let puid = self.entities[p].uid;
        let index = e.passengers.iter().position(|&u| u == puid).map_or(-1, |k| k as i32);
        let y_rot = self.entity_y_rot(v);
        let point = match &e.kind {
            EntityKind::Boat(b) => {
                // `AbstractBoat.getPassengerAttachmentPoint`.
                let mut offset = crate::boat::single_passenger_offset(&b.id);
                if e.passengers.len() > 1 {
                    offset = if index == 0 { 0.2 } else { -0.6 };
                    if self.is_living(p) && super::type_in_tag(&self.living(p).id, "minecraft:animal_like") {
                        offset += 0.2;
                    }
                }
                let height = crate::boat::HEIGHT;
                let ride = if crate::boat::is_raft(&b.id) { height * 0.8888889f32 } else { height / 3.0f32 };
                y_rot_vec([0.0, ride as f64, offset as f64], -y_rot * (std::f32::consts::PI / 180.0))
            }
            // `AbstractMinecart.getPassengerAttachmentPoint`: they sit lower.
            EntityKind::Minecart(_)
                if matches!(&*self.entity_type_id(p), "minecraft:villager" | "minecraft:wandering_trader") =>
            {
                [0.0; 3]
            }
            _ => {
                let id = self.entity_type_id(v);
                let points = type_info(&id).map_or(&[][..], |t| t.passengers);
                let (scale, fallback_h) = match &e.kind {
                    EntityKind::Living(l) => {
                        let s = if l.is_marker() {
                            0.0
                        } else if l.is_baby() && l.armor_stand.is_some() {
                            0.5
                        } else {
                            1.0
                        };
                        (s * l.scale as f64, l.size().1 as f64)
                    }
                    _ => (1.0, e.size().1 as f64),
                };
                let raw = if points.is_empty() {
                    [0.0, fallback_h, 0.0]
                } else {
                    let k = index.clamp(0, points.len() as i32 - 1) as usize;
                    let q = points[k];
                    [q[0] * scale, q[1] * scale, q[2] * scale]
                };
                transform(raw, y_rot)
            }
        };
        [e.pos[0] + point[0], e.pos[1] + point[1], e.pos[2] + point[2]]
    }

    /// The passenger's `getVehicleAttachmentPoint`.
    fn vehicle_attachment(&self, p: usize) -> [f64; 3] {
        let id = self.entity_type_id(p);
        let points = type_info(&id).map_or(&[][..], |t| t.vehicle);
        let scale = match &self.entities[p].kind {
            EntityKind::Living(l) if l.is_marker() => 0.0,
            EntityKind::Living(l) if l.is_baby() && l.armor_stand.is_some() => 0.5 * l.scale as f64,
            EntityKind::Living(l) => l.scale as f64,
            _ => 1.0,
        };
        let raw = points.first().map_or([0.0; 3], |q| [q[0] * scale, q[1] * scale, q[2] * scale]);
        transform(raw, self.entity_y_rot(p))
    }

    /// `positionRider(passenger)`: the passenger is set on its seat.
    pub(crate) fn position_rider(&mut self, v: usize, p: usize) {
        let puid = self.entities[p].uid;
        if !self.entities[v].passengers.contains(&puid) {
            return;
        }
        let at = self.passenger_riding_position(v, p);
        let off = self.vehicle_attachment(p);
        self.set_entity_pos(p, [at[0] - off[0], at[1] - off[1], at[2] - off[2]]);
        if matches!(self.entities[v].kind, EntityKind::Boat(_)) {
            self.boat_turn_rider(v, p);
        }
        if self.is_mob(v) {
            let kind = self.mob_kind(v);
            kind.after_position_rider(self, v, p);
        }
    }

    /// The rest of `AbstractBoat.positionRider`: a rider turns with the boat, and
    /// `clampRotation` keeps it facing within 105 degrees of the bow.
    fn boat_turn_rider(&mut self, v: usize, p: usize) {
        if self.entity_type_is(p, "minecraft:can_turn_in_boats") {
            return;
        }
        let delta = crate::boat::delta_rotation(self, v);
        let boat_yaw = self.entity_y_rot(v);
        let full = self.entities[v].passengers.len() >= crate::boat::max_passengers(&self.boat_id(v));
        let pid = self.entities[p].uid;
        match &mut self.entities[p].kind {
            EntityKind::Living(l) => {
                l.y_rot += delta;
                l.y_head_rot += delta;
                // `calculatePassengerBodyYRot`.
                let animal = super::type_in_tag(&l.id, "minecraft:animal_like");
                let body =
                    if animal && full { boat_yaw + if pid.is_multiple_of(2) { 90.0 } else { 270.0 } } else { boat_yaw };
                l.y_body_rot = body;
                if l.mob.is_some() {
                    l.y_rot = body;
                    // `Mob.clampHeadRotationToBody`, with `getMaxHeadYRot` 75.
                    let head = l.y_head_rot;
                    let d = crate::minecart::wrap_degrees(l.y_body_rot - head);
                    let target = d.clamp(-75.0, 75.0);
                    l.y_head_rot = head + d - target;
                } else {
                    let d = crate::minecart::wrap_degrees(l.y_rot - body);
                    let target = d.clamp(-105.0, 105.0);
                    l.y_rot += target - d;
                }
            }
            EntityKind::Boat(b) => {
                b.y_rot += delta;
                let d = crate::minecart::wrap_degrees(b.y_rot - boat_yaw);
                let target = d.clamp(-105.0, 105.0);
                b.y_rot += target - d;
            }
            EntityKind::Minecart(c) => {
                c.y_rot += delta;
                let d = crate::minecart::wrap_degrees(c.y_rot - boat_yaw);
                let target = d.clamp(-105.0, 105.0);
                c.y_rot += target - d;
            }
            _ => {}
        }
    }

    fn boat_id(&self, v: usize) -> String {
        match &self.entities[v].kind {
            EntityKind::Boat(b) => b.id.clone(),
            _ => String::new(),
        }
    }

    /// `ServerLevel.tickPassenger` for each passenger of `v`.
    pub(crate) fn tick_passengers(&mut self, v: usize) {
        let passengers = self.entities[v].passengers.clone();
        let vuid = self.entities[v].uid;
        for uid in passengers {
            let Some(p) = self.find_entity(uid) else { continue };
            if !self.entities[p].alive || self.entities[p].vehicle != Some(vuid) {
                self.entity_stop_riding(p);
                continue;
            }
            // `commonTick`.
            self.common_tick(p);
            // `rideTick`: still, its own tick, then back on its seat.
            self.entities[p].vel = [0.0; 3];
            self.tick_one(p);
            if let Some(now) = self.entities[p].vehicle.and_then(|u| self.find_entity(u)) {
                self.position_rider(now, p);
            }
            if self.is_living(p) {
                // `LivingEntity.rideTick`: `resetFallDistance`.
                self.entities[p].fall_distance = 0.0;
            }
            self.tick_passengers(p);
        }
    }

    /// `Entity.commonTick`.
    pub(crate) fn common_tick(&mut self, i: usize) {
        let e = &mut self.entities[i];
        if e.invulnerable_time > 0 {
            e.invulnerable_time -= 1;
        }
        e.old_pos = e.pos;
        // `Entity.computeSpeed`, which each `tick` runs before it moves.
        let last = e.last_known_pos.unwrap_or(e.pos);
        e.last_known_speed = [e.pos[0] - last[0], e.pos[1] - last[1], e.pos[2] - last[2]];
        e.last_known_pos = Some(e.pos);
        e.ticks += 1;
    }
}
