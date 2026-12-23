//! How a living entity moves by itself: `LivingEntity.travel` in air, water and lava, friction and
//! speed (`handleRelativeFrictionAndCalculateMovement`, `getFrictionInfluencedSpeed`), climbing,
//! jumping (`jumpFromGround`), gravity with slow falling and levitation, and the footsteps
//! `Entity.applyMovementEmissionAndPlaySound` sends as vibrations.

use crate::Sim;
use crate::entity::{Aabb, EntityKind, cell};
use crate::solid::{Solid, collide_with};
use crate::placing::{cos, sin};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;

/// `LivingEntity.computeModifiedFriction`.
fn modified_friction(friction: f32, modifier: f32) -> f32 {
    (1.0f32 - (1.0f32 - friction) * modifier).clamp(0.0, 1.0)
}

impl Sim {
    /// `LivingEntity.getEffectiveGravity`: slow falling caps it while falling.
    pub(crate) fn effective_gravity(&self, i: usize) -> f64 {
        let g = self.entities[i].gravity();
        if self.is_living(i) && self.entities[i].vel[1] <= 0.0 && self.living(i).has_effect("minecraft:slow_falling") {
            g.min(0.01)
        } else {
            g
        }
    }

    /// `getAirDrag`, which restitution after a bounce uses.
    pub(crate) fn air_drag(&self, i: usize) -> f64 {
        if self.is_living(i) {
            let base = if self.omnidirectional_air_mover(i) { 0.91 } else { 0.98 };
            modified_friction(base, self.living(i).attributes.value("minecraft:air_drag_modifier") as f32) as f64
        } else {
            // `AbstractMinecart`, `AbstractBoat`, `AbstractArrow`, `ThrowableProjectile` and
            // `LlamaSpit` have their own.
            let drag = match self.entities[i].kind {
                EntityKind::Minecart(_) => 0.95f32,
                EntityKind::Boat(_) => 1.0,
                EntityKind::Arrow { .. } | EntityKind::Thrown { .. } | EntityKind::LlamaSpit => 0.99,
                _ => 0.98,
            };
            drag as f64
        }
    }

    /// `omnidirectionalAirMover`, which only some mobs override.
    fn omnidirectional_air_mover(&self, i: usize) -> bool {
        self.is_mob(i) && self.mob_kind(i).omnidirectional_air_mover(self, i)
    }

    /// `maxUpStep`: the `step_height` attribute; nothing else steps up.
    pub(crate) fn max_up_step(&self, i: usize) -> f32 {
        if self.is_mob(i)
            && let Some(s) = self.mob_kind(i).max_up_step(self, i)
        {
            return s;
        }
        if !self.is_living(i) {
            return 0.0;
        }
        // `LivingEntity.maxUpStep`: at least a block with a player steering it.
        let step = self.living(i).attributes.value("minecraft:step_height") as f32;
        if self.controlling_player(i).is_some() { step.max(1.0) } else { step }
    }

    /// `Entity.collide`, with the step up over low blocks for an entity with a step height.
    pub(crate) fn collide_entity(&self, i: usize, movement: [f64; 3]) -> [f64; 3] {
        self.count_entity(crate::meter::Work::EntityCollide, i);
        let step = self.max_up_step(i);
        if step <= 0.0 {
            return self.move_box(&self.entities[i].aabb(), movement, &self.coll_ctx(i));
        }
        let ctx = self.coll_ctx(i);
        let b = self.entities[i].aabb();
        let towards = expand_towards(&expand_towards(&b, movement), [0.0, step as f64, 0.0]);
        let entity_colliders = self.entity_colliders(Some(i), &towards);
        let movement_step = if len_sqr(movement) == 0.0 {
            movement
        } else {
            collide_with(movement, &b, &self.solids_with(&entity_colliders, &expand_towards(&b, movement), &ctx))
        };
        let x_hit = movement[0] != movement_step[0];
        let y_hit = movement[1] != movement_step[1];
        let z_hit = movement[2] != movement_step[2];
        let ground_after = y_hit && movement[1] < 0.0;
        if (ground_after || self.entities[i].on_ground) && (x_hit || z_hit) {
            let grounded = if ground_after { offset(&b, [0.0, movement_step[1], 0.0]) } else { b };
            let mut up = expand_towards(&grounded, [movement[0], step as f64, movement[2]]);
            if !ground_after {
                up = expand_towards(&up, [0.0, -1.0e-5f32 as f64, 0.0]);
            }
            let colliders = self.solids_with(&entity_colliders, &up, &ctx);
            let skip = movement_step[1] as f32;
            for h in candidate_heights(&grounded, &colliders, step, skip) {
                let from_ground = collide_with([movement[0], h as f64, movement[2]], &grounded, &colliders);
                let hd = |v: [f64; 3]| v[0] * v[0] + v[2] * v[2];
                if hd(from_ground) > hd(movement_step) {
                    let to_ground = b[1] - grounded[1];
                    return [from_ground[0], from_ground[1] - to_ground, from_ground[2]];
                }
            }
        }
        movement_step
    }

    /// `Entity.moveRelative`: input turned by the yaw and scaled by `speed`, added to the motion.
    pub(crate) fn move_relative(&mut self, i: usize, speed: f32, input: [f64; 3]) {
        if len_sqr(input) < 1.0e-7 {
            return;
        }
        let d = input_vector(input, speed, self.living(i).y_rot);
        let v = &mut self.entities[i].vel;
        *v = [v[0] + d[0], v[1] + d[1], v[2] + d[2]];
    }

    /// `LivingEntity.onClimbable`: in a climbable block, or an open trapdoor over a ladder facing
    /// its way. It remembers the place, as the game does.
    pub(crate) fn on_climbable(&mut self, i: usize) -> bool {
        // `Player.onClimbable`.
        if self.is_flying(i) {
            return false;
        }
        // A type's own `onClimbable` (a spider climbs what it bumps into).
        if self.is_mob(i)
            && let Some(c) = self.mob_kind(i).on_climbable(self.mob(i))
        {
            return c;
        }
        let p = self.entities[i].block_pos();
        if self.is_gliding(i) && self.p.info(self.get(p)).has_tag("minecraft:can_glide_through") {
            return false;
        }
        let climb = self.climbable_at(p);
        if climb {
            self.living_mut(i).last_climbable = Some(p);
        }
        climb
    }

    /// The test in `onClimbable`, without remembering.
    pub(crate) fn climbable_at(&self, p: Pos) -> bool {
        let s = self.get(p);
        let info = self.p.info(s);
        if info.has_tag("minecraft:climbable") {
            return true;
        }
        if info.is_a("TrapDoorBlock") && self.p.data.get(s, "open") == Some("true") {
            let below = self.get(p.below());
            return self.p.info(below).id == "minecraft:ladder"
                && self.p.data.get(below, "facing") == self.p.data.get(s, "facing");
        }
        false
    }

    /// `LivingEntity.travel`.
    pub(crate) fn living_travel(&mut self, i: usize, input: [f64; 3]) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if kind.travel(self, i, input) {
                return;
            }
        }
        if self.is_player(i) {
            return self.player_travel(i, input);
        }
        self.living_travel_base(i, input);
    }

    /// `Player.travel`. The server runs it too and keeps the speed it leaves, though the player
    /// then goes back where its client is.
    fn player_travel(&mut self, i: usize, input: [f64; 3]) {
        if self.entities[i].vehicle.is_some() {
            return self.living_travel_base(i, input);
        }
        if self.is_swimming(i) {
            let look = self.look_angle(i)[1];
            let p = self.entities[i].pos;
            let head = Pos::new(cell(p[0]), cell(p[1] + 1.0 - 0.1), cell(p[2]));
            if look <= 0.0 || self.living(i).jumping || self.fluid_at(head).is_some() {
                let v = &mut self.entities[i].vel;
                v[1] += (look - v[1]) * if look < -0.2 { 0.085 } else { 0.06 };
            }
        }
        let y = self.entities[i].vel[1];
        self.living_travel_base(i, input);
        if self.is_living(i) && self.is_flying(i) {
            self.entities[i].vel[1] = y * 0.6;
        }
    }

    /// `LivingEntity.travel`, for a type whose own `travel` calls `super.travel`.
    pub(crate) fn living_travel_base(&mut self, i: usize, input: [f64; 3]) {
        // `shouldTravelInFluid`: in water or lava, unless it is a flying player or stands on the fluid where it is (a strider on lava).
        let in_liquid =
            self.entities[i].in_water > 0.0 || self.entities[i].in_lava > 0.0;
        let in_liquid = in_liquid
            && !self.is_flying(i)
            && !(self.stands_on_lava(i)
                && self.fluid_at(self.entities[i].block_pos()).is_some_and(|f| f.kind == crate::fluids::FluidKind::Lava));
        if in_liquid {
            self.travel_in_fluid(i, input);
        } else if self.is_gliding(i) {
            self.travel_fall_flying(i, input);
        } else {
            self.travel_in_air(i, input);
        }
    }

    /// `travelInAir`.
    fn travel_in_air(&mut self, i: usize, input: [f64; 3]) {
        let below = self.below_affecting(i);
        let l = self.living(i);
        let friction_mod = l.attributes.value("minecraft:friction_modifier") as f32;
        let block_friction = if self.entities[i].on_ground {
            modified_friction(self.p.data.blocks[self.block(self.get(below)) as usize].motion[0], friction_mod)
        } else {
            1.0
        };
        let movement = self.relative_friction_movement(i, input, block_friction);
        if !self.entities[i].alive {
            return;
        }
        let mut my = movement[1];
        if let Some(lev) = self.living(i).effect("minecraft:levitation") {
            my += (0.05 * (lev.amplifier + 1) as f64 - movement[1]) * 0.2;
        } else {
            my -= self.effective_gravity(i);
        }
        if self.living(i).discard_friction {
            self.entities[i].vel = [movement[0], my, movement[2]];
            return;
        }
        let drag_mod = self.living(i).attributes.value("minecraft:air_drag_modifier") as f32;
        let air_drag = modified_friction(0.91, drag_mod);
        let friction = block_friction * air_drag;
        let vertical = if self.omnidirectional_air_mover(i) { air_drag } else { modified_friction(0.98, drag_mod) };
        self.entities[i].vel = [movement[0] * friction as f64, my * vertical as f64, movement[2] * friction as f64];
    }

    /// `handleRelativeFrictionAndCalculateMovement`.
    fn relative_friction_movement(&mut self, i: usize, input: [f64; 3], friction: f32) -> [f64; 3] {
        let speed = self.friction_influenced_speed(i, friction);
        self.move_relative(i, speed, input);
        self.handle_on_climbable(i);
        let v = self.entities[i].vel;
        self.entity_move(i, v);
        let mut m = self.entities[i].vel;
        if !self.entities[i].alive || !self.is_living(i) {
            return m;
        }
        let l = self.living(i);
        let pushing = self.entities[i].horizontal_collision || l.jumping;
        let walks_snow = l.was_in_powder_snow && self.walks_on_powder_snow(i);
        if pushing && (self.on_climbable(i) || walks_snow) {
            m[1] = 0.2;
        }
        m
    }

    /// `PowderSnowBlock.canEntityWalkOnPowderSnow`.
    /// `LivingEntity.canStandOnFluid(lava)` for entity `i`: a strider.
    pub(crate) fn stands_on_lava(&self, i: usize) -> bool {
        self.is_mob(i) && self.mob_kind(i).stands_on_lava()
    }

    pub(crate) fn walks_on_powder_snow(&self, i: usize) -> bool {
        if !self.is_living(i) {
            return false;
        }
        let l = self.living(i);
        super::type_in_tag(&l.id, "minecraft:powder_snow_walkable_mobs")
            || l.item(super::Slot::Feet).is_some_and(|s| s.item == "minecraft:leather_boots")
    }

    /// `handleOnClimbable`: on a ladder the speed is held to 0.15 and the fall forgotten.
    fn handle_on_climbable(&mut self, i: usize) {
        if !self.on_climbable(i) {
            return;
        }
        self.entities[i].fall_distance = 0.0;
        let max = 0.15f32 as f64;
        let v = self.entities[i].vel;
        let mut y = v[1].max(-max);
        // `isSuppressingSlidingDownLadder`: a sneaking player holds on.
        let holds = self.player_state(i).is_some_and(|p| p.crouching);
        if y < 0.0 && holds && self.p.info(self.get(self.entities[i].block_pos())).id != "minecraft:scaffolding" {
            y = 0.0;
        }
        self.entities[i].vel = [v[0].clamp(-max, max), y, v[2].clamp(-max, max)];
    }

    /// `getFrictionInfluencedSpeed`.
    fn friction_influenced_speed(&self, i: usize, friction: f32) -> f32 {
        let speed = self.living(i).speed;
        if self.entities[i].on_ground {
            if friction as f64 > 0.6 { speed * (0.21600002f32 / (friction * friction * friction)) } else { speed }
        } else {
            // `getFlyingSpeed`: no player controls it.
            0.02
        }
    }

    /// `travelInFluid`.
    fn travel_in_fluid(&mut self, i: usize, input: [f64; 3]) {
        let falling = self.entities[i].vel[1] <= 0.0;
        let old_y = self.entities[i].pos[1];
        let gravity = self.effective_gravity(i);
        if self.entities[i].in_water > 0.0 {
            // A type's own `travelInWater` (guardians).
            let own = self.is_mob(i) && {
                let kind = self.mob_kind(i);
                kind.travel_in_water(self, i, input)
            };
            if !own {
                self.travel_in_water(i, input, gravity, falling, old_y);
            }
        } else {
            self.travel_in_lava(i, input, gravity, falling, old_y);
        }
        if !self.entities[i].alive {
            return;
        }
        // `floatInLiquidWhileRidden`.
        let l = self.living(i);
        if !self.entities[i].passengers.is_empty() && super::type_in_tag(&l.id, "minecraft:can_float_while_ridden") {
            let depth = self.entities[i].in_water.max(self.entities[i].in_lava);
            if depth > self.fluid_jump_threshold(i) {
                self.entities[i].vel[1] += 0.04f32 as f64;
            }
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.after_travel_in_fluid(self, i);
        }
    }

    /// `travelInWater`.
    fn travel_in_water(&mut self, i: usize, input: [f64; 3], gravity: f64, falling: bool, old_y: f64) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if kind.travel_in_water(self, i, input) {
                return;
            }
        }
        let l = self.living(i);
        let sprints = self.player_state(i).is_some_and(|p| p.sprinting);
        // `getWaterSlowDown`.
        let mut slow = match () {
            _ if sprints => 0.9f32,
            _ if self.is_mob(i) => self.mob_kind(i).water_slow_down(),
            _ => 0.8f32,
        };
        let mut speed = 0.02f32;
        let mut walker = l.attributes.value("minecraft:water_movement_efficiency") as f32;
        if !self.entities[i].on_ground {
            walker *= 0.5;
        }
        if walker > 0.0 {
            slow += (0.54600006f32 - slow) * walker;
            speed += (l.speed - speed) * walker;
        }
        if l.has_effect("minecraft:dolphins_grace") {
            slow = 0.96;
        }
        self.move_relative(i, speed, input);
        let v = self.entities[i].vel;
        self.entity_move(i, v);
        if !self.entities[i].alive {
            return;
        }
        let mut m = self.entities[i].vel;
        if self.entities[i].horizontal_collision && self.on_climbable(i) {
            m[1] = 0.2;
        }
        let m = [m[0] * slow as f64, m[1] * 0.8f32 as f64, m[2] * slow as f64];
        self.entities[i].vel = self.fluid_falling_adjusted(i, gravity, falling, m);
        self.jump_out_of_fluid(i, old_y);
    }

    /// `getFluidFallingAdjustedMovement`: only a player sprints here, and then does not sink.
    fn fluid_falling_adjusted(&self, i: usize, gravity: f64, falling: bool, m: [f64; 3]) -> [f64; 3] {
        if gravity == 0.0 || self.player_state(i).is_some_and(|p| p.sprinting) {
            return m;
        }
        let yd = if falling && (m[1] - 0.005).abs() >= 0.003 && (m[1] - gravity / 16.0).abs() < 0.003 {
            -0.003
        } else {
            m[1] - gravity / 16.0
        };
        [m[0], yd, m[2]]
    }

    /// `travelFallFlying`: a glider that meets a ladder stops, and one that hits a wall is hurt
    /// by the speed it loses.
    fn travel_fall_flying(&mut self, i: usize, input: [f64; 3]) {
        if self.on_climbable(i) {
            self.travel_in_air(i, input);
            if self.is_living(i) {
                self.set_gliding(i, None);
            }
            return;
        }
        let across = |v: [f64; 3]| (v[0] * v[0] + v[2] * v[2]).sqrt();
        let last = across(self.entities[i].vel);
        let v = self.fall_flying_movement(i, self.entities[i].vel);
        self.entities[i].vel = v;
        self.entity_move(i, v);
        // `handleFallFlyingCollisions`.
        let damage = ((last - across(self.entities[i].vel)) * 10.0 - 3.0) as f32;
        if self.entities[i].horizontal_collision && damage > 0.0 {
            self.living_hurt(i, &super::DamageSource::of("minecraft:fly_into_wall"), damage);
        }
    }

    /// `updateFallFlyingMovement`.
    fn fall_flying_movement(&self, i: usize, v: [f64; 3]) -> [f64; 3] {
        let look = self.look_angle(i);
        let lean = self.living(i).x_rot * (std::f32::consts::PI / 180.0);
        let look_across = (look[0] * look[0] + look[2] * look[2]).sqrt();
        let move_across = (v[0] * v[0] + v[2] * v[2]).sqrt();
        let lift = (lean as f64).cos() * (lean as f64).cos();
        let mut m = [v[0], v[1] + self.effective_gravity(i) * (-1.0 + lift * 0.75), v[2]];
        if m[1] < 0.0 && look_across > 0.0 {
            let convert = m[1] * -0.1 * lift;
            m = [m[0] + look[0] * convert / look_across, m[1] + convert, m[2] + look[2] * convert / look_across];
        }
        if lean < 0.0 && look_across > 0.0 {
            let convert = move_across * -sin(lean as f64) as f64 * 0.04;
            m = [m[0] + -look[0] * convert / look_across, m[1] + convert * 3.2, m[2] + -look[2] * convert / look_across];
        }
        if look_across > 0.0 {
            m[0] += (look[0] / look_across * move_across - m[0]) * 0.1;
            m[2] += (look[2] / look_across * move_across - m[2]) * 0.1;
        }
        [m[0] * 0.99f32 as f64, m[1] * 0.98f32 as f64, m[2] * 0.99f32 as f64]
    }

    /// `Player.maybeBackOffFromEdge`: a sneaking player on the ground goes no further, in steps
    /// of 0.05, than where it would drop more than it can step.
    pub(crate) fn back_off_from_edge(&self, i: usize, delta: [f64; 3]) -> [f64; 3] {
        if delta[1] > 0.0 || self.is_flying(i) || !self.player_state(i).is_some_and(|p| p.crouching) {
            return delta;
        }
        let down = self.max_up_step(i);
        let e = &self.entities[i];
        let (b, fell) = (e.aabb(), e.fall_distance);
        let ctx = self.coll_ctx(i);
        // `canFallAtLeast`.
        let falls = |x: f64, z: f64, height: f64| {
            let e = 1.0e-7;
            self.no_collision(&[b[0] + e + x, b[1] - height - e, b[2] + e + z, b[3] - e + x, b[1], b[5] - e + z], &ctx)
        };
        // `isAboveGround`.
        if !(e.on_ground || fell < down as f64 && !falls(0.0, 0.0, down as f64 - fell)) {
            return delta;
        }
        let less = |d: f64, step: f64| if d.abs() <= 0.05 { 0.0 } else { d - step };
        let [mut x, y, mut z] = delta;
        // `Math.signum`, which is zero for zero.
        let step = |d: f64| if d == 0.0 { 0.0 } else { d.signum() * 0.05 };
        let (step_x, step_z) = (step(x), step(z));
        while x != 0.0 && falls(x, 0.0, down as f64) {
            x = less(x, step_x);
        }
        while z != 0.0 && falls(0.0, z, down as f64) {
            z = less(z, step_z);
        }
        while x != 0.0 && z != 0.0 && falls(x, z, down as f64) {
            (x, z) = (less(x, step_x), less(z, step_z));
        }
        [x, y, z]
    }

    /// `travelInLava`.
    fn travel_in_lava(&mut self, i: usize, input: [f64; 3], gravity: f64, falling: bool, old_y: f64) {
        self.move_relative(i, 0.02, input);
        let v = self.entities[i].vel;
        self.entity_move(i, v);
        if !self.entities[i].alive {
            return;
        }
        if self.entities[i].in_lava <= self.fluid_jump_threshold(i) {
            let v = self.entities[i].vel;
            let m = [v[0] * 0.5, v[1] * 0.8f32 as f64, v[2] * 0.5];
            self.entities[i].vel = self.fluid_falling_adjusted(i, gravity, falling, m);
        } else {
            let v = &mut self.entities[i].vel;
            *v = [v[0] * 0.5, v[1] * 0.5, v[2] * 0.5];
        }
        if gravity != 0.0 {
            self.entities[i].vel[1] += -gravity / 4.0;
        }
        self.jump_out_of_fluid(i, old_y);
    }

    /// `jumpOutOfFluid`: against a wall with room above, it hops out if it jumps, swims or is
    /// controlled by a rider.
    fn jump_out_of_fluid(&mut self, i: usize, old_y: f64) {
        let swims = self.is_swimming(i) || self.is_mob(i) && self.mob_kind(i).is_swimming(self, i);
        let ridden = self.controlling_player(i).is_some() || self.is_mob(i) && self.mob_has_controlling_passenger(i);
        if !(self.living(i).jumping || swims || ridden) {
            return;
        }
        let m = self.entities[i].vel;
        if self.entities[i].horizontal_collision {
            let dy = m[1] + 0.6f32 as f64 - self.entities[i].pos[1] + old_y;
            if self.entity_is_free(i, [m[0], dy, m[2]]) {
                self.entities[i].vel = [m[0], 0.3f32 as f64, m[2]];
            }
        }
    }

    /// `Entity.isFree(xa, ya, za)`: no collision and no liquid in the moved box.
    pub(crate) fn entity_is_free(&self, i: usize, d: [f64; 3]) -> bool {
        let b = offset(&self.entities[i].aabb(), d);
        self.no_collision(&b, &self.coll_ctx(i)) && !self.contains_any_liquid(&b)
    }

    /// `BlockGetter.containsAnyLiquid`.
    pub(crate) fn contains_any_liquid(&self, b: &Aabb) -> bool {
        for x in cell(b[0])..b[3].ceil() as i32 {
            for y in cell(b[1])..b[4].ceil() as i32 {
                for z in cell(b[2])..b[5].ceil() as i32 {
                    if self.fluid_at(Pos::new(x, y, z)).is_some() {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// `getFluidJumpThreshold`.
    pub(crate) fn fluid_jump_threshold(&self, i: usize) -> f64 {
        if self.is_mob(i)
            && let Some(t) = self.mob_kind(i).fluid_jump_threshold(self, i)
        {
            return t;
        }
        if (self.entities[i].eye_height() as f64) < 0.4 { 0.0 } else { 0.4 }
    }

    /// `Entity.getBlockJumpFactor`.
    fn block_jump_factor(&self, i: usize) -> f32 {
        let here = self.p.data.blocks[self.block(self.get(self.entities[i].block_pos())) as usize].motion[2];
        let below = self.p.data.blocks[self.block(self.get(self.below_affecting(i))) as usize].motion[2];
        if here as f64 == 1.0 { below } else { here }
    }

    /// `LivingEntity.jumpFromGround`.
    pub(crate) fn jump_from_ground(&mut self, i: usize) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if kind.jump_from_ground(self, i) {
                return;
            }
        }
        let power = self.jump_power(i);
        if power > 1.0e-5 {
            let v = &mut self.entities[i].vel;
            v[1] = (power as f64).max(v[1]);
        }
        if let Some(sprints) = self.player_state(i).map(|p| p.sprinting) {
            if sprints && power > 1.0e-5 {
                let angle = (self.living(i).y_rot * (std::f32::consts::PI / 180.0)) as f64;
                let v = &mut self.entities[i].vel;
                v[0] += -crate::placing::sin(angle) as f64 * 0.2;
                v[2] += crate::placing::cos(angle) as f64 * 0.2;
            }
            // `ServerPlayer.jumpFromGround`.
            self.player_exhaust(i, if sprints { 0.2 } else { 0.05 });
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.after_jump_from_ground(self, i);
        }
    }

    /// `LivingEntity.getJumpPower()`: the jump strength by the block's jump factor, and jump
    /// boost.
    pub(crate) fn jump_power(&self, i: usize) -> f32 {
        let l = self.living(i);
        let boost = l.effect("minecraft:jump_boost").map_or(0.0, |e| 0.1f32 * (e.amplifier as f32 + 1.0));
        // `getJumpPower()`: a mob type may pass its own multiplier to `getJumpPower(multiplier)`.
        let scale = if self.is_mob(i) { self.mob_kind(i).jump_power_scale(self, i) } else { 1.0 };
        l.attributes.value("minecraft:jump_strength") as f32 * scale * self.block_jump_factor(i) + boost
    }

    /// The jumping part of `aiStep`.
    pub(crate) fn living_jump(&mut self, i: usize) {
        // `getFluidsToJumpIn`: on the ground only those deep enough to swim in.
        let on_ground = self.entities[i].on_ground;
        let threshold = if on_ground { self.fluid_jump_threshold(i) } else { 0.0 };
        let e = &self.entities[i];
        let (water, lava) = (e.in_water > threshold, e.in_lava > threshold);
        if water || lava {
            self.jump_in_liquid(i, !water);
        } else if on_ground && self.living(i).no_jump_delay == 0 {
            self.jump_from_ground(i);
            self.living_mut(i).no_jump_delay = 10;
        }
    }

    /// `jumpInLiquid(fluids)`, which `lava` alone or water is among: the type's own if it has one
    /// (magma cubes in lava, bees), else
    /// `LivingEntity`'s 0.04 up, or `Mob`'s 0.3 for one whose navigation cannot float.
    fn jump_in_liquid(&mut self, i: usize, lava: bool) {
        let own = self.is_mob(i) && {
            let kind = self.mob_kind(i);
            kind.jump_in_liquid(self, i, lava)
        };
        if !own {
            let floats = !self.is_mob(i) || self.mob(self.mob_steered(i)).nav.as_ref().is_none_or(|n| n.can_float());
            self.entities[i].vel[1] += if floats { 0.04f32 as f64 } else { 0.3 };
        }
    }

    /// `Entity.getMovementEmission`: whether moving makes sounds, and game events.
    pub(crate) fn movement_emission(&self, i: usize) -> (bool, bool) {
        match &self.entities[i].kind {
            EntityKind::Minecart(_) | EntityKind::Boat(_) => (false, true),
            EntityKind::FallingBlock { .. }
            | EntityKind::Item { .. }
            | EntityKind::PrimedTnt { .. }
            | EntityKind::Arrow { .. }
            | EntityKind::FishingBobber(_)
            | EntityKind::ExperienceOrb { .. }
            | EntityKind::EndCrystal { .. } => (false, false),
            EntityKind::Living(l) if l.mob.is_some() => self.mob_kind(i).movement_emission(),
            // `Player.getMovementEmission`: none while flying, or crouching on the ground.
            EntityKind::Living(l) if l.player.is_some() => {
                let quiet = l.player.as_ref().is_some_and(|p| p.crouching) && self.entities[i].on_ground;
                let loud = !quiet && !self.is_flying(i);
                (loud, loud)
            }
            _ => (true, true),
        }
    }

    /// `Entity.applyMovementEmissionAndPlaySound`: a step sound and a `step` vibration each time
    /// the entity has gone a block's length on the ground or on rails, `swim` in water.
    pub(crate) fn emit_movement(
        &mut self,
        i: usize,
        moved: [f64; 3],
        effect_pos: Pos,
        sounds: bool,
        events: bool,
    ) {
        let moved_dist = ((len_sqr(moved)).sqrt() * 0.6f32 as f64) as f32;
        let horizontal = ((moved[0] * moved[0] + moved[2] * moved[2]).sqrt() * 0.6f32 as f64) as f32;
        let support = self.on_pos(i, 1.0e-5f32 as f64);
        let support_state = self.get(support);
        let climbable = |sim: &Sim, s| {
            let info = sim.p.info(s);
            info.has_tag("minecraft:climbable") || info.id == "minecraft:powder_snow"
        };
        let climbing = climbable(self, support_state);
        self.entities[i].move_dist += if climbing { moved_dist } else { horizontal };
        // `flyDist += movedDistance`, kept by the types that read it.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.add_fly_dist(self, i, moved_dist);
        }
        let e = &self.entities[i];
        if e.move_dist > e.next_step && !self.p.is_air(support_state) {
            let only_effect = support == effect_pos;
            let effect_state = self.get(effect_pos);
            let mut produced = self.step_effects(i, effect_pos, effect_state, sounds, only_effect, moved);
            if !only_effect {
                produced |= self.step_effects(i, support, support_state, false, events, moved);
            }
            if produced {
                let next = self.next_step(i);
                self.entities[i].next_step = next;
            } else if self.entities[i].in_water > 0.0 {
                let next = self.next_step(i);
                self.entities[i].next_step = next;
                if sounds {
                    // `waterSwimSound`: `1.0F + (random.nextFloat() - random.nextFloat()) * 0.4F`.
                    let r = &mut self.entities[i].random;
                    r.next_float();
                    r.next_float();
                }
                if events {
                    let uid = self.entities[i].uid;
                    let at = self.entities[i].pos;
                    self.game_event(GameEvent::Swim, at, Context::of(Some(Source::Entity(uid)), None));
                }
            }
        } else if self.p.is_air(support_state) && self.is_mob(i) {
            // `processFlappingMovement`: a flapping flier makes a `flap` game event.
            let kind = self.mob_kind(i);
            if kind.is_flapping(self, i) {
                kind.on_flap(self, i);
                if events {
                    let uid = self.entities[i].uid;
                    let at = self.entities[i].pos;
                    self.game_event(GameEvent::Flap, at, Context::of(Some(Source::Entity(uid)), None));
                }
            }
        }
    }

    /// `nextStep`, by the mob type's override.
    fn next_step(&self, i: usize) -> f32 {
        if self.is_mob(i) {
            self.mob_kind(i).next_step(self, i)
        } else {
            self.entities[i].move_dist as i32 as f32 + 1.0
        }
    }

    /// `vibrationAndSoundEffectsFromBlock`.
    fn step_effects(
        &mut self,
        i: usize,
        pos: Pos,
        s: rdk_core::data::StateId,
        sound: bool,
        vibrate: bool,
        moved: [f64; 3],
    ) -> bool {
        if self.p.is_air(s) {
            return false;
        }
        let info = self.p.info(s);
        let climbable = info.has_tag("minecraft:climbable") || info.id == "minecraft:powder_snow";
        let player = self.player_state(i);
        let sneaking = player.is_some_and(|p| p.pose == crate::mob::PlayerPose::Crouching) && moved[1] == 0.0;
        let on_rails = matches!(&self.entities[i].kind, EntityKind::Minecart(c) if c.on_rails);
        if !(self.entities[i].on_ground || climbable || sneaking || on_rails) || self.is_swimming(i) {
            return false;
        }
        if sound {
            // `walkingStepSound`: an amethyst block's chime draws its pitch.
            let crystal = self.p.info(s).has_tag("minecraft:crystal_sound_blocks");
            let ticks = self.entities[i].ticks as i32;
            let l = &mut self.entities[i];
            if crystal && ticks >= l.last_crystal_tick + 20 {
                l.crystal_intensity *= 0.997f64.powi(ticks - l.last_crystal_tick) as f32;
                l.crystal_intensity = (l.crystal_intensity + 0.07).min(1.0);
                l.last_crystal_tick = ticks;
                // `0.5F + crystalSoundIntensity * random.nextFloat() * 1.2F`.
                self.entities[i].random.next_float();
            }
        }
        if vibrate {
            let uid = self.entities[i].uid;
            let at = self.entities[i].pos;
            self.game_event(GameEvent::Step, at, Context::of(Some(Source::Entity(uid)), Some(s)));
        }
        let _ = pos;
        true
    }
}

/// `Entity.getInputVector`.
pub(crate) fn input_vector(input: [f64; 3], speed: f32, y_rot: f32) -> [f64; 3] {
    let len = len_sqr(input);
    if len < 1.0e-7 {
        return [0.0; 3];
    }
    let d = if len > 1.0 { len.sqrt() } else { 1.0 };
    let m = input.map(|v| v / d * speed as f64);
    let s = sin((y_rot * (std::f32::consts::PI / 180.0)) as f64) as f64;
    let c = cos((y_rot * (std::f32::consts::PI / 180.0)) as f64) as f64;
    [m[0] * c - m[2] * s, m[1], m[2] * c + m[0] * s]
}

fn len_sqr(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// `AABB.expandTowards`.
pub(crate) fn expand_towards(b: &Aabb, d: [f64; 3]) -> Aabb {
    let mut o = *b;
    for k in 0..3 {
        if d[k] < 0.0 {
            o[k] += d[k];
        } else if d[k] > 0.0 {
            o[k + 3] += d[k];
        }
    }
    o
}

/// `AABB.move`.
pub(crate) fn offset(b: &Aabb, d: [f64; 3]) -> Aabb {
    [b[0] + d[0], b[1] + d[1], b[2] + d[2], b[3] + d[0], b[4] + d[1], b[5] + d[2]]
}

/// `Entity.collectCandidateStepUpHeights`: the planes across the colliders' grids within reach, as
/// floats above the box, sorted.
fn candidate_heights(b: &Aabb, colliders: &[Solid], max: f32, skip: f32) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    for c in colliders {
        for coord in &c.ys {
            let rel = (coord - b[1]) as f32;
            if rel < 0.0 || rel == skip {
                continue;
            }
            if rel > max {
                break;
            }
            if !out.contains(&rel) {
                out.push(rel);
            }
        }
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

#[cfg(test)]
mod tests {
    use crate::{Rules, Sim};
    use rdk_core::{BlockState, Pos, data::GameData};
    use std::sync::Arc;

    /// `restituteMovementAfterCollisions` with `ThrowableProjectile.getAirDrag`, 0.99, of a
    /// snowball that something moves down onto slime.
    #[test]
    fn a_moved_snowball_bounces_with_its_own_air_drag() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = Arc::new(GameData::from_json(&text).expect("game data"));
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        let slime = data.id_of(&BlockState::parse("slime_block").unwrap()).unwrap();
        sim.put(Pos::new(0, 1, 0), slime);
        let v = -0.5;
        let ball = sim.summon_projectile(sim.held("snowball"), [0.5, 2.25, 0.5], [0.0, v, 0.0], None).unwrap();
        let i = sim.index_of(ball).unwrap();
        let gravity = sim.entities[i].gravity();
        sim.entity_move(i, [0.0, v, 0.0]);
        let portion = -0.25 / v;
        let drag = 1.0 + portion * (0.99f32 as f64 - 1.0);
        assert_eq!(sim.entities[i].vel[1], (portion * gravity - v) * drag * 0.8f32 as f64);
    }
}
