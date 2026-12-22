//! A player moving as its client says: `ServerGamePacketListenerImpl.handleMovePlayer`. The
//! server moves no player by itself (`isClientAuthoritative`): it checks each step the client
//! reports, and works out the fall from it.

use crate::Sim;
use super::player::PlayerPose;

/// What gravity adds to the speed of a client that stands still, `0.08 * 0.98`.
const REST: f64 = -0.0784000015258789;

impl Sim {
    /// Moves player `uid` to `at` in one step of its client, which says whether it is
    /// `on_ground` there (`handlePlayerPositionChange`). A step into blocks is taken back.
    /// Call it at most once before each tick; the game drops a client that sends more. Whether
    /// the player went.
    ///
    /// A sneaking player goes no further than the edge of what it stands on
    /// (`maybeBackOffFromEdge`), so a step well past it is taken back.
    pub fn walk_player(&mut self, uid: u64, at: [f64; 3], on_ground: bool) -> bool {
        self.step_player(uid, at, on_ground, None)
    }

    /// [`Sim::walk_player`] by a client that says whether it bumped into a wall
    /// (`horizontalCollision`), which ends a riptide's spin. Without that the server's own move
    /// decides, which a step already cut short at the wall does not bump.
    pub fn walk_player_into(&mut self, uid: u64, at: [f64; 3], on_ground: bool, wall: bool) -> bool {
        self.step_player(uid, at, on_ground, Some(wall))
    }

    fn step_player(&mut self, uid: u64, at: [f64; 3], on_ground: bool, wall: Option<bool>) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i) && self.entities[i].alive) else { return false };
        if self.entities[i].vehicle.is_some() || self.is_sleeping(i) {
            return false;
        }
        // `containsInvalidValues`, for which the game drops the client. An infinite step is not one
        // to it, but goes too far below.
        if at.iter().any(|c| c.is_nan()) {
            return false;
        }
        // `clampHorizontal` and `clampVertical`.
        let at = [at[0].clamp(-3.0e7, 3.0e7), at[1].clamp(-2.0e7, 2.0e7), at[2].clamp(-3.0e7, 3.0e7)];
        let start = self.entities[i].pos;
        let step = [at[0] - start[0], at[1] - start[1], at[2] - start[2]];
        // `shouldCheckPlayerMovement`: more than 10 blocks past its speed is too quick, and
        // for a glider more than 17.
        let v = self.entities[i].vel;
        let sqr = |v: [f64; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        let glides = self.is_gliding(i);
        let limit = if glides { 300.0 } else { 100.0 };
        if sqr(step) - sqr(v) > limit
            && self.rule_on("player_movement_check", true)
            && (!glides || self.rule_on("elytra_movement_check", true))
        {
            self.teleport_back(i, start);
            return false;
        }
        let old_box = self.entities[i].aabb();
        let up = step[1] > 0.0;
        if self.entities[i].on_ground && !on_ground && up {
            self.jump_from_ground(i);
            self.award_custom(i, "jump", 1);
        }
        self.entity_move(i, step);
        let Some(i) = self.index_of(uid).filter(|&i| self.entities[i].alive) else { return false };
        // The height never counts: the game sets it to nothing whatever it is.
        let now = self.entities[i].pos;
        let (dx, dz) = (at[0] - now[0], at[2] - now[2]);
        let free = self.is_creative(i) || self.is_spectator(i) || self.living(i).impulse_grace > 0;
        let wrong = dx * dx + dz * dz > 0.0625 && !free;
        let ctx = self.coll_ctx(i);
        let went = self.entities[i].no_physics
            || (!wrong || !self.no_collision(&old_box, &ctx)) && !self.collides_with_anything_new(i, old_box, at);
        // `setOnGroundWithMovement`, then `doCheckFallDamage`. A step taken back falls nothing, and
        // leaves the ground as the server's move found it.
        let moved = if went { step } else { [0.0; 3] };
        if went {
            self.set_entity_pos(i, at);
            self.entities[i].on_ground = on_ground;
            if let Some(wall) = wall {
                self.entities[i].horizontal_collision = wall;
            }
        } else {
            self.teleport_back(i, start);
        }
        self.check_support(i, on_ground, moved);
        let on = self.on_pos(i, 0.2f32 as f64);
        let state = self.get(on);
        if !self.touching_unloaded_chunk(i) {
            self.check_fall_damage(i, moved[1], state, on);
        }
        let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return went };
        if !went {
            return false;
        }
        // `handlePlayerKnownMovement`.
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.known_movement = step;
            p.received_movement = true;
        }
        if up {
            self.entities[i].fall_distance = 0.0;
        }
        let e = &self.entities[i];
        let in_liquid = e.vel[1] < 1.0e-5f32 as f64 && (e.in_water > 0.0 || e.in_lava > 0.0);
        let spins = self.player_state(i).is_some_and(|p| p.spin_attack.is_some());
        if on_ground || in_liquid || self.on_climbable(i) || self.is_spectator(i) || spins || self.is_gliding(i) {
            self.try_reset_impulse(i);
        }
        self.check_movement_statistics(i, step);
        true
    }

    /// `teleport` to where the player was before the step (`teleportSetPosition`): its speed and
    /// the moves of this tick are forgotten.
    fn teleport_back(&mut self, i: usize, to: [f64; 3]) {
        self.set_entity_pos(i, to);
        let e = &mut self.entities[i];
        e.old_pos = to;
        e.vel = [0.0; 3];
        e.moves.clear();
    }

    /// `ServerPlayer.checkMovementStatistics`, for how far the step tires the player.
    fn check_movement_statistics(&mut self, i: usize, d: [f64; 3]) {
        if d == [0.0; 3] {
            return;
        }
        // `Math.round((float)Math.sqrt(...) * 100.0F)`.
        let cm = |sqr: f64| (sqr.sqrt() as f32 * 100.0 + 0.5).floor();
        let far = cm(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
        let across = cm(d[0] * d[0] + d[2] * d[2]);
        let e = &self.entities[i];
        let (under, wet, on_ground) = (e.eye_in_water, e.in_water > 0.0, e.on_ground);
        let (swims, sprints) = self.player_state(i).map_or((false, false), |p| (self.is_swimming(i), p.sprinting));
        let tired = if swims || under {
            0.01f32 * far * 0.01
        } else if wet {
            0.01f32 * across * 0.01
        } else if !self.on_climbable(i) && on_ground && sprints {
            0.1f32 * across * 0.01
        } else {
            0.0
        };
        let sneaks = self.player_state(i).is_some_and(|p| p.pose == PlayerPose::Crouching);
        // Less than half a centimetre is counted too where the game does not ask, which starts a
        // score at nothing.
        let (what, count, least) = if swims {
            ("swim_one_cm", far, 1.0)
        } else if under {
            ("walk_under_water_one_cm", far, 1.0)
        } else if wet {
            ("walk_on_water_one_cm", across, 1.0)
        } else if self.on_climbable(i) {
            // `Math.round(dy * 100.0)`, of a step up.
            ("climb_one_cm", if d[1] > 0.0 { (d[1] * 100.0 + 0.5).floor() as f32 } else { -1.0 }, 0.0)
        } else if on_ground {
            (if sprints { "sprint_one_cm" } else if sneaks { "crouch_one_cm" } else { "walk_one_cm" }, across, 1.0)
        } else if self.is_gliding(i) {
            ("aviate_one_cm", far, 0.0)
        } else {
            ("fly_one_cm", across, 26.0)
        };
        if count >= least {
            self.award_custom(i, what, count as i32);
        }
        self.player_exhaust(i, tired);
    }

    /// `handleClientTickEnd`, which reaches the server before its next tick: a client that has
    /// reported no step since the last one stands still.
    pub(crate) fn end_client_ticks(&mut self) {
        for i in 0..self.entities.len() {
            if self.is_player(i)
                && let Some(p) = self.living_mut(i).player.as_mut()
                && !std::mem::take(&mut p.received_movement)
            {
                p.known_movement = [0.0; 3];
            }
        }
    }

    /// Whether a client that stays where it is stands on something: gravity pulls it down and it
    /// does not go.
    pub(crate) fn player_rests(&mut self, i: usize) {
        if self.entities[i].no_physics || self.entities[i].vehicle.is_some() {
            return;
        }
        let moved = self.collide_entity(i, [0.0, REST, 0.0]);
        let on_ground = moved[1] != REST;
        self.entities[i].on_ground = on_ground;
        self.check_support(i, on_ground, moved);
    }
}
