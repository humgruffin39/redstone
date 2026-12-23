//! Vehicles a player steers: `ServerGamePacketListenerImpl.handleMoveVehicle`, which puts the
//! vehicle where the player's client says it went, and the client's own half of
//! `AbstractBoat.tick`, which paddles a boat by the keys the player holds.
//!
//! The server never moves a steered vehicle by itself. Mobs' riders are moved only by
//! [`Sim::move_vehicle`]: what the client works out for a horse or a pig is not copied.

use crate::Sim;
use crate::boat::Status;
use crate::entity::{Aabb, EntityKind, intersects, len_sqr};
use crate::minecart::wrap_degrees;
use crate::placing::{cos, sin};
use rdk_core::Pos;

type V = [f64; 3];

/// What a player's client knows of the boat it steers that the server does not.
#[derive(Clone, Debug, Default)]
pub(crate) struct Helm {
    /// The player's entity id.
    player: u64,
    vel: V,
    delta_rotation: f32,
    status: Option<Status>,
    last_yd: f64,
}

impl Helm {
    /// Sets the vertical speed the client gives the boat.
    pub(crate) fn lift(&mut self, vy: f64) {
        self.vel[1] = vy;
    }
}

fn moved(b: Aabb, d: V) -> Aabb {
    [b[0] + d[0], b[1] + d[1], b[2] + d[2], b[3] + d[0], b[4] + d[1], b[5] + d[2]]
}

/// `AABB.deflate(1.0E-5F)`.
fn deflated(b: Aabb) -> Aabb {
    let e = 1.0e-5f32 as f64;
    [b[0] + e, b[1] + e, b[2] + e, b[3] - e, b[4] - e, b[5] - e]
}

fn minus(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

impl Sim {
    /// The vehicle at the bottom of what player `p` rides, if `p` steers it.
    fn steered_root(&self, p: usize) -> Option<usize> {
        let mut root = p;
        while let Some(v) = self.entities[root].vehicle.and_then(|u| self.index_of(u)) {
            root = v;
        }
        (root != p && self.controlling_player(root) == Some(p)).then_some(root)
    }

    /// The end of `ServerGamePacketListenerImpl.tickPlayer`: which vehicle player `p` steers, and
    /// where it is, for the moves its client sends until the next tick.
    pub(crate) fn note_steered_vehicle(&mut self, p: usize) {
        let good = self.steered_root(p).map(|v| (self.entities[v].uid, self.entities[v].pos));
        if let Some(s) = self.living_mut(p).player.as_mut() {
            s.steered = good.map(|(uid, at)| (uid, at, at));
        }
    }

    /// `handleMoveVehicle`: the client of `player` moves the vehicle it steers to `at`, turned to
    /// `y_rot` and `x_rot`. The vehicle must have been steered when the last tick ended. Returns
    /// whether the server took the move; one through blocks or over ten blocks it refuses.
    pub fn move_vehicle(&mut self, player: u64, at: V, y_rot: f32, x_rot: f32, on_ground: bool) -> bool {
        let Some(p) = self.index_of(player).filter(|&p| self.is_player(p)) else { return false };
        let Some(v) = self.steered_root(p) else { return false };
        let Some((uid, first, last)) = self.player_state(p).and_then(|s| s.steered) else { return false };
        if uid != self.entities[v].uid || !at.iter().all(|c| c.is_finite()) || !(y_rot + x_rot).is_finite() {
            return false;
        }
        let old = self.entities[v].pos;
        let target = [at[0].clamp(-3.0e7, 3.0e7), at[1].clamp(-2.0e7, 2.0e7), at[2].clamp(-3.0e7, 3.0e7)];
        let (y_rot, x_rot) = (wrap_degrees(y_rot), wrap_degrees(x_rot));
        if len_sqr(minus(target, first)) - len_sqr(self.entities[v].vel) > 100.0 {
            return false;
        }
        let old_box = self.entities[v].aabb();
        if self.is_living(v) && self.climbable_at(self.entities[v].block_pos()) {
            self.entities[v].fall_distance = 0.0;
        }
        self.entity_move(v, minus(target, last));
        let Some(v) = self.index_of(uid) else { return false };
        // The height the server could not follow is forgiven.
        let here = self.entities[v].pos;
        let (dx, dz) = (target[0] - here[0], target[2] - here[2]);
        let wrong = dx * dx + dz * dz > 0.0625;
        if wrong && self.no_collision(&old_box, &self.coll_ctx(v)) || self.collides_with_anything_new(v, old_box, target) {
            self.snap_vehicle(v, old, y_rot, x_rot);
            self.entities[v].moves.pop();
            return false;
        }
        self.snap_vehicle(v, target, y_rot, x_rot);
        let went = minus(self.entities[v].pos, old);
        if let Some(s) = self.living_mut(p).player.as_mut() {
            s.known_movement = went;
            s.received_movement = true;
        }
        // `setOnGroundWithMovement`.
        self.entities[v].on_ground = on_ground;
        self.check_support(v, on_ground, went);
        self.client_fall(v, went, on_ground);
        if let (Some(v), Some(p)) = (self.index_of(uid), self.index_of(player)) {
            let at = self.entities[v].pos;
            if let Some(s) = self.living_mut(p).player.as_mut() {
                s.steered = Some((uid, first, at));
            }
        }
        true
    }

    /// `absSnapTo`.
    fn snap_vehicle(&mut self, v: usize, at: V, y_rot: f32, x_rot: f32) {
        self.set_entity_pos(v, at);
        match &mut self.entities[v].kind {
            EntityKind::Boat(b) => b.y_rot = y_rot,
            EntityKind::Living(l) => {
                l.y_rot = y_rot;
                l.y_rot_o = y_rot;
                l.x_rot = x_rot.clamp(-90.0, 90.0);
            }
            _ => {}
        }
    }

    /// `isEntityCollidingWithAnythingNew`: whether a shape is in its way at `to` that was not
    /// where it stood.
    pub(crate) fn collides_with_anything_new(&self, v: usize, old: Aabb, to: V) -> bool {
        let new = deflated(moved(self.entities[v].aabb(), minus(to, self.entities[v].pos)));
        let old_in = deflated(old);
        let mut ctx = self.coll_ctx(v);
        if self.entity_colliders(Some(v), &new).iter().any(|b| !intersects(b, &old_in)) {
            return true;
        }
        ctx.bottom = old[1];
        let mut blocks: Vec<Pos> = self.colliders_at(&new, &ctx).into_iter().map(|c| c.0).collect();
        blocks.dedup();
        let before = self.colliders_at(&old_in, &ctx);
        blocks.iter().any(|p| before.iter().all(|(q, _)| q != p))
    }

    /// One tick of the client of `player`, which steers a boat with the keys of its
    /// [`crate::PlayerInput`]: `AbstractBoat.tick` where the client has the say (`floatBoat`,
    /// `controlBoat` and `move`), the paddles, and the move it sends the server. Call it between
    /// ticks; the boat starts from rest. Returns whether the server took the move.
    pub fn paddle_boat(&mut self, player: u64) -> bool {
        let Some(p) = self.index_of(player).filter(|&p| self.is_player(p)) else { return false };
        let Some(v) = self.steered_root(p).filter(|&v| matches!(self.entities[v].kind, EntityKind::Boat(_))) else {
            return false;
        };
        let keys = self.player_state(p).map(|s| s.input).unwrap_or_default();
        // The client's boat is a copy that shares only its place with the server's.
        let server = self.entities[v].clone();
        let mut helm = self.boat_mut_at(v).helm.take().filter(|h| h.player == player).unwrap_or_default();
        helm.player = player;
        self.entities[v].vel = helm.vel;
        self.entities[v].was_touching_water = true;
        let b = self.boat_mut_at(v);
        b.set_client(helm.delta_rotation, helm.status, helm.last_yd);
        self.boat_update_status(v);
        self.fluid_interaction(v);
        self.float_boat(v);
        self.control_boat(v, keys);
        let last_yd = self.client_move(v);
        let (at, vel, on_ground) = (self.entities[v].pos, self.entities[v].vel, self.entities[v].on_ground);
        let b = self.boat(v);
        let (y_rot, delta_rotation, status) = (b.y_rot, b.delta_rotation(), b.status);
        self.entities[v] = server;
        let paddles = [keys.right && !keys.left || keys.forward, keys.left && !keys.right || keys.forward];
        let b = self.boat_mut_at(v);
        b.helm = Some(Box::new(Helm { player, vel, delta_rotation, status, last_yd }));
        // `handlePaddleBoat`.
        b.paddles = paddles;
        // The rest of `positionRider`, for the player the client moves itself.
        let l = self.living_mut(p);
        l.y_rot += delta_rotation;
        l.y_head_rot += delta_rotation;
        self.move_vehicle(player, at, y_rot, 0.0, on_ground)
    }

    /// `AbstractBoat.controlBoat`.
    fn control_boat(&mut self, v: usize, keys: crate::PlayerInput) {
        let b = self.boat_mut_at(v);
        let mut acceleration = 0.0f32;
        let turn = keys.right as i32 as f32 - keys.left as i32 as f32;
        b.turn_by(turn);
        if keys.right != keys.left && !keys.forward && !keys.backward {
            acceleration += 0.005;
        }
        if keys.forward {
            acceleration += 0.04;
        }
        if keys.backward {
            acceleration -= 0.005;
        }
        let rad = b.y_rot * (std::f32::consts::PI / 180.0);
        let vel = &mut self.entities[v].vel;
        vel[0] += (sin(-rad as f64) * acceleration) as f64;
        vel[2] += (cos(rad as f64) * acceleration) as f64;
    }

    /// `Entity.move` as the client runs it, without what only the server does to the world.
    /// Returns the vertical speed `AbstractBoat.checkFallDamage` keeps.
    fn client_move(&mut self, v: usize) -> f64 {
        let mut delta = self.entities[v].vel;
        let stuck = self.entities[v].stuck;
        if len_sqr(stuck) > 1.0e-7 {
            delta = [delta[0] * stuck[0], delta[1] * stuck[1], delta[2] * stuck[2]];
            self.entities[v].vel = [0.0; 3];
        }
        let movement = self.collide_entity(v, delta);
        let len = len_sqr(movement);
        if len > 1.0e-7 || len_sqr(delta) - len < 1.0e-7 {
            let at = self.entities[v].pos;
            self.set_entity_pos(v, [at[0] + movement[0], at[1] + movement[1], at[2] + movement[2]]);
        }
        let hit = |k: usize| (delta[k] - movement[k]).abs() >= 1.0e-5f32 as f64;
        let (x_hit, z_hit) = (hit(0), hit(2));
        let vertical = delta[1] != movement[1];
        let e = &mut self.entities[v];
        e.vertical_collision = vertical;
        e.on_ground = vertical && delta[1] < 0.0;
        let last_yd = e.vel[1];
        self.check_support(v, self.entities[v].on_ground, movement);
        let effect = self.get(self.on_pos(v, 0.2f32 as f64));
        if vertical || x_hit || z_hit {
            self.entities[v].vel = self.restituted(v, effect, x_hit, z_hit, movement).0;
        }
        let speed = self.speed_factor(v) as f64;
        let vel = &mut self.entities[v].vel;
        vel[0] *= speed;
        vel[2] *= speed;
        last_yd
    }
}
