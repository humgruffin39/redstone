//! A player moving as its client says: `ServerGamePacketListenerImpl.handleMovePlayer`. The
//! server moves no player by itself (`isClientAuthoritative`): it checks each step the client
//! reports, and works out the fall from it.

use crate::Sim;
use crate::entity::Aabb;

/// What gravity adds to the speed of a client that stands still, `0.08 * 0.98`.
const REST: f64 = -0.0784000015258789;

fn deflate(b: &Aabb) -> Aabb {
    let by = 1.0e-5f32 as f64;
    std::array::from_fn(|k| if k < 3 { b[k] + by } else { b[k] - by })
}

impl Sim {
    /// Moves player `uid` to `at` in one step of its client, which says whether it is
    /// `on_ground` there (`handlePlayerPositionChange`). A step into blocks is taken back.
    /// Call it at most once before each tick; the game drops a client that sends more. Whether
    /// the player went.
    ///
    /// The step of a sneaking player is taken as its client has cut it short at an edge.
    pub fn walk_player(&mut self, uid: u64, at: [f64; 3], on_ground: bool) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i) && self.entities[i].alive) else { return false };
        if self.entities[i].vehicle.is_some() || self.is_sleeping(i) {
            return false;
        }
        let start = self.entities[i].pos;
        let step = [at[0] - start[0], at[1] - start[1], at[2] - start[2]];
        // `shouldCheckPlayerMovement`: more than 10 blocks past its speed is too quick.
        let v = self.entities[i].vel;
        let sqr = |v: [f64; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        if sqr(step) - sqr(v) > 100.0 && self.rule_on("player_movement_check", true) {
            return false;
        }
        let old_box = self.entities[i].aabb();
        let up = step[1] > 0.0;
        if self.entities[i].on_ground && !on_ground && up {
            self.jump_from_ground(i);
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
            || (!wrong || !self.no_collision(&old_box, &ctx)) && !self.collides_with_new(i, &old_box, at);
        let end = if went { at } else { start };
        self.set_entity_pos(i, end);
        // `setOnGroundWithMovement`, then `doCheckFallDamage`. A step taken back falls nothing.
        let moved = if went { step } else { [0.0; 3] };
        self.entities[i].on_ground = on_ground;
        self.check_support(i, on_ground, moved);
        let on = self.on_pos(i, 0.2f32 as f64);
        let state = self.get(on);
        self.check_fall_damage(i, moved[1], state, on);
        let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return went };
        if !went {
            return false;
        }
        // `handlePlayerKnownMovement`.
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.known_movement = step;
        }
        if up {
            self.entities[i].fall_distance = 0.0;
        }
        let e = &self.entities[i];
        let in_liquid = e.vel[1] < 1.0e-5f32 as f64 && (e.in_water > 0.0 || e.in_lava > 0.0);
        let spins = self.player_state(i).is_some_and(|p| p.spin_attack.is_some());
        if on_ground || in_liquid || self.on_climbable(i) || self.is_spectator(i) || spins {
            self.try_reset_impulse(i);
        }
        true
    }

    /// `isEntityCollidingWithAnythingNew`: something at `at` that was not in the way before.
    fn collides_with_new(&self, i: usize, old: &Aabb, at: [f64; 3]) -> bool {
        let e = &self.entities[i];
        let b = e.aabb();
        let there = deflate(&std::array::from_fn(|k| b[k] + at[k % 3] - e.pos[k % 3]));
        let ctx = self.coll_ctx(i);
        let old = deflate(old);
        self.colliders(&there, &ctx)
            .into_iter()
            .chain(self.entity_colliders(Some(i), &there))
            .any(|c| !crate::entity::intersects(&c, &old))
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
