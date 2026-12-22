//! `NewMinecartBehavior`: how a minecart moves in a world with the `minecart_improvements`
//! experiment. It follows its rails to the end of each block and goes on into the next within the
//! same tick, so it goes as fast as the game rule `max_minecart_speed` lets it round any corner.
//!
//! The steps it keeps for clients to draw between (`lerpSteps`) are left out: nothing on the
//! server reads them.

use super::{CartKind, exits, horizontal, is_slope, normalize, wrap_degrees};
use crate::Sim;
use crate::blocks::P;
use crate::entity::{EntityKind, cell, len_sqr};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

type V = [f64; 3];

/// The game's `1.0E-5F`, below which it takes a distance for none.
const TINY: f64 = 1.0e-5f32 as f64;

/// `NewMinecartBehavior.TrackIteration`: what is left of a tick's way, and which changes of speed
/// it has had, each of which comes once a tick.
struct Way {
    left: f64,
    first: bool,
    sloped: bool,
    halted: bool,
    boosted: bool,
}

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn minus(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: V) -> f64 {
    len_sqr(a).sqrt()
}

/// `Vec3.horizontal`.
fn flat(a: V) -> V {
    [a[0], 0.0, a[2]]
}

/// `Vec3.horizontalDistanceSqr`.
fn flat_sqr(a: V) -> f64 {
    a[0] * a[0] + a[2] * a[2]
}

/// An end of a rail, half a block from the middle of its block.
fn half(e: [i32; 3]) -> V {
    scale(e.map(|c| c as f64), 0.5)
}

/// `Vec3.atBottomCenterOf`.
fn bottom_centre(p: Pos) -> V {
    [p.x as f64 + 0.5, p.y as f64 + 0.0, p.z as f64 + 0.5]
}

/// The angle of `Math.atan2(y, x)` in degrees, as the game turns it into a float.
fn degrees(y: f64, x: f64) -> f32 {
    (y.atan2(x) * 180.0 / std::f64::consts::PI) as f32
}

/// `isDecending`.
fn descends(v: V, shape: &str) -> bool {
    match shape {
        "ascending_east" => v[0] < 0.0,
        "ascending_west" => v[0] > 0.0,
        "ascending_north" => v[2] > 0.0,
        "ascending_south" => v[2] < 0.0,
        _ => false,
    }
}

impl Sim {
    /// `MinecartCollisionContext.setupContext`: a minecart on a rail passes through the block
    /// under it and, on a slope, the one the slope leads up to.
    pub(crate) fn minecart_ignores(&self, i: usize) -> [Option<Pos>; 2] {
        if !self.rules.minecart_improvements || !self.is_cart(i) {
            return [None; 2];
        }
        let pos = self.current_block_pos_or_rail_below(i);
        let state = self.get(pos);
        if !self.is_rail(state) {
            return [None; 2];
        }
        let up = match self.rail_shape(state) {
            "ascending_east" => Some(Dir::East),
            "ascending_west" => Some(Dir::West),
            "ascending_north" => Some(Dir::North),
            "ascending_south" => Some(Dir::South),
            _ => None,
        };
        [Some(pos.below()), up.map(|d| pos.offset(d))]
    }

    /// `NewMinecartBehavior.tick` on the server.
    pub(super) fn new_behavior_tick(&mut self, i: usize) {
        if self.entities[i].first_tick {
            let state = self.get(self.current_block_pos_or_rail_below(i));
            self.cart_mut(i).on_rails = self.is_rail(state);
            self.adjust_to_rails_here(i);
        }
        self.minecart_gravity(i);
        self.new_move_along_track(i);
    }

    /// `adjustToRails` for the block the minecart is in, as `AbstractMinecart.createMinecart`
    /// calls it.
    pub(super) fn adjust_to_rails_here(&mut self, i: usize) {
        let pos = self.current_block_pos_or_rail_below(i);
        self.adjust_to_rails(i, pos, self.get(pos));
    }

    /// `adjustToRails`: puts the minecart on the line of the rail `state` at `pos` and turns it
    /// along it.
    fn adjust_to_rails(&mut self, i: usize, pos: Pos, state: StateId) {
        if !self.is_rail(state) {
            return;
        }
        let shape = self.rail_shape(state);
        let (e0, e1) = exits(shape);
        let (exit0, exit1) = (half(e0), half(e1));
        let (mut out, mut inward) = (flat(exit0), flat(exit1));
        let v = self.entities[i].vel;
        if length(v) > TINY && dot(v, out) < dot(v, inward) || descends(inward, shape) {
            std::mem::swap(&mut out, &mut inward);
        }
        let turned = if self.cart(i).flipped { 180.0f32 } else { 0.0 };
        let mut y_rot = 180.0f32 - degrees(out[2], out[0]);
        y_rot += turned;
        let was = self.entities[i].pos;
        let centre = bottom_centre(pos);
        let target = if exit0[0] != exit1[0] && exit0[2] != exit1[2] {
            // A corner: the nearest place on the line between its ends.
            let along = minus(exit1, exit0);
            let from0 = minus(minus(was, centre), exit0);
            let travel = scale(along, dot(along, from0) / dot(along, along));
            y_rot = 180.0f32 - degrees(travel[2], travel[0]);
            y_rot += turned;
            add(add(centre, exit0), travel)
        } else {
            let across = minus(exit0, exit1);
            let x = if across[2] != 0.0 { centre[0] } else { was[0] };
            let z = if across[0] != 0.0 { centre[2] } else { was[2] };
            [x, pos.y as f64, z]
        };
        self.set_entity_pos(i, add(was, minus(target, was)));
        let at = self.entities[i].pos;
        let mut x_rot = 0.0f32;
        let mut up = 0.1;
        if exit0[1] != exit1[1] {
            let low = add(centre, inward);
            up = length(minus(at, low)) + 0.1;
            x_rot = if self.cart(i).flipped { 45.0 } else { -45.0 };
        }
        self.set_entity_pos(i, add(at, [0.0, up, 0.0]));
        self.set_cart_rotation(i, y_rot, x_rot);
    }

    /// `NewMinecartBehavior.setRotation`: a minecart sent back the way it came keeps facing as it
    /// did, and counts as flipped.
    fn set_cart_rotation(&mut self, i: usize, mut y_rot: f32, mut x_rot: f32) {
        let c = self.cart_mut(i);
        let diff = (y_rot - c.y_rot).abs() as f64;
        if (175.0..=185.0).contains(&diff) {
            c.flipped = !c.flipped;
            y_rot -= 180.0;
            x_rot *= -1.0;
        }
        c.y_rot = y_rot % 360.0;
        self.entities[i].rot[1] = x_rot.clamp(-45.0, 45.0) % 360.0;
    }

    /// `NewMinecartBehavior.moveAlongTrack`: block by block, until the tick's way is gone.
    fn new_move_along_track(&mut self, i: usize) {
        let mut way = Way { left: 0.0, first: true, sloped: false, halted: false, boosted: false };
        while (way.first || way.left > TINY) && self.entities[i].alive {
            let initial = self.entities[i].vel;
            let pos = self.current_block_pos_or_rail_below(i);
            let state = self.get(pos);
            let on_rails = self.is_rail(state);
            if self.cart(i).on_rails != on_rails {
                self.cart_mut(i).on_rails = on_rails;
                self.adjust_to_rails(i, pos, state);
            }
            if on_rails {
                // `resetFallDistance` and `setOldPosAndRot`.
                let e = &mut self.entities[i];
                e.fall_distance = 0.0;
                e.old_pos = e.pos;
                let c = self.cart_mut(i);
                c.y_rot_o = c.y_rot;
                if self.p.info(state).id == "minecraft:activator_rail" {
                    self.activate_minecart(i, self.p.flag(state, P::Powered));
                }
                let shape = self.rail_shape(state).to_string();
                let v = self.track_speed(i, flat(initial), &mut way, pos, state, &shape);
                way.left = if way.first { horizontal(v) } else { way.left + (horizontal(v) - horizontal(initial)) };
                self.entities[i].vel = v;
                way.left = self.step_along_track(i, pos, &shape, way.left);
                // `MinecartHopper.makeStepAlongTrack`: it looks for items at every step.
                if self.cart(i).kind == CartKind::Hopper {
                    self.hopper_cart_consume(i);
                }
            } else {
                self.come_off_track(i);
                way.left = 0.0;
            }
            let step = minus(self.entities[i].pos, self.entities[i].old_pos);
            let far = length(step);
            if far > TINY {
                self.turn_along(i, step);
            }
            if far > TINY || way.first {
                // Twice, as the game does it: first along the moves made, then along the straight
                // line from where the step began.
                self.apply_block_effects(i);
                self.apply_block_effects(i);
            }
            way.first = false;
        }
    }

    /// The part of `moveAlongTrack` that turns the minecart the way it went, by `step`.
    fn turn_along(&mut self, i: usize, step: V) {
        let on_rails = self.cart(i).on_rails;
        let on_ground = self.entities[i].on_ground;
        if flat_sqr(step) > TINY {
            let mut y_rot = 180.0f32 - degrees(step[2], step[0]);
            let mut x_rot = if on_ground && !on_rails { 0.0 } else { 90.0f32 - degrees(horizontal(step), step[1]) };
            if self.cart(i).flipped {
                y_rot += 180.0;
                x_rot *= -1.0;
            }
            self.set_cart_rotation(i, y_rot, x_rot);
        } else if !on_rails {
            // `Mth.rotLerp`: level on the ground, and slowly so in the air.
            let x_rot = &mut self.entities[i].rot[1];
            *x_rot = if on_ground { 0.0 } else { *x_rot + 0.2f32 * wrap_degrees(0.0 - *x_rot) };
        }
    }

    /// `calculateTrackSpeed`: what the rail `state` at `pos` makes of the speed `v`.
    fn track_speed(&mut self, i: usize, mut v: V, way: &mut Way, pos: Pos, state: StateId, shape: &str) -> V {
        if !way.sloped {
            let sloped = self.slope_speed(i, v, shape);
            if flat_sqr(sloped) != flat_sqr(v) {
                way.sloped = true;
                v = sloped;
            }
        }
        if way.first {
            let ridden = self.player_input_speed(i, v);
            if flat_sqr(ridden) != flat_sqr(v) {
                way.halted = true;
                v = ridden;
            }
        }
        let powered_rail = self.p.info(state).id == "minecraft:powered_rail";
        let powered = powered_rail && self.p.flag(state, P::Powered);
        if !way.halted && powered_rail && !powered {
            // `calculateHaltTrackSpeed`.
            let halted = if length(v) < 0.03 { [0.0; 3] } else { scale(v, 0.5) };
            if flat_sqr(halted) != flat_sqr(v) {
                way.halted = true;
                v = halted;
            }
        }
        if way.first {
            v = self.natural_slowdown(i, v);
            if len_sqr(v) > 0.0 {
                let speed = length(v).min(self.cart_max_speed(i));
                v = scale(normalize(v), speed);
            }
        }
        if !way.boosted && powered {
            // `calculateBoostTrackSpeed`.
            let boosted = if length(v) > 0.01 {
                scale(normalize(v), length(v) + 0.06)
            } else {
                match self.redstone_direction(pos, shape) {
                    Some(d) => scale(d, length(v) + 0.2),
                    None => v,
                }
            };
            if flat_sqr(boosted) != flat_sqr(v) {
                way.boosted = true;
                v = boosted;
            }
        }
        v
    }

    /// `calculateSlopeSpeed`.
    fn slope_speed(&self, i: usize, v: V, shape: &str) -> V {
        let mut slide = 0.0078125f64.max(horizontal(v) * 0.02);
        if self.is_in_water(i) {
            slide *= 0.2;
        }
        match shape {
            "ascending_east" => add(v, [-slide, 0.0, 0.0]),
            "ascending_west" => add(v, [slide, 0.0, 0.0]),
            "ascending_north" => add(v, [0.0, 0.0, slide]),
            "ascending_south" => add(v, [0.0, 0.0, -slide]),
            _ => v,
        }
    }

    /// `calculatePlayerInputSpeed`: a player in it gets a slow minecart going.
    fn player_input_speed(&self, i: usize, v: V) -> V {
        let rider = self.entities[i].passengers.first().and_then(|&u| self.index_of(u));
        let Some(player) = rider.filter(|&p| self.is_player(p)) else { return v };
        let intent = self.move_intent(player);
        if len_sqr(intent) > 0.0 {
            let way = normalize(intent);
            if len_sqr(way) > 0.0 && flat_sqr(v) < 0.01 {
                return add(v, scale(normalize(flat(way)), 0.001));
            }
        }
        v
    }

    /// `AbstractMinecart.getRedstoneDirection` of a powered powered rail: away from the solid
    /// block at one of its ends.
    fn redstone_direction(&self, pos: Pos, shape: &str) -> Option<V> {
        let ends = match shape {
            "east_west" => [(Dir::West, [1.0, 0.0, 0.0]), (Dir::East, [-1.0, 0.0, 0.0])],
            "north_south" => [(Dir::North, [0.0, 0.0, 1.0]), (Dir::South, [0.0, 0.0, -1.0])],
            _ => return None,
        };
        ends.into_iter().find(|(d, _)| self.conductor_at(pos.offset(*d))).map(|(_, away)| away)
    }

    /// `stepAlongTrack`: goes `left` along the rail at `pos`, but no further than its end. Gives
    /// what is left of the way.
    fn step_along_track(&mut self, i: usize, pos: Pos, shape: &str, left: f64) -> f64 {
        if left < TINY {
            return 0.0;
        }
        let old = self.entities[i].pos;
        let (e0, e1) = exits(shape);
        let mut movement = flat(self.entities[i].vel);
        if length(movement) < TINY {
            self.entities[i].vel = [0.0; 3];
            return 0.0;
        }
        let in_hill = e0[1] != e1[1];
        let (mut out, inward) = (flat(half(e0)), flat(half(e1)));
        if dot(movement, out) < dot(movement, inward) {
            out = inward;
        }
        // A hair past the end, which is in the next block.
        let mut end = add(add(add(bottom_centre(pos), out), [0.0, 0.1, 0.0]), scale(normalize(out), TINY));
        if in_hill && !descends(movement, shape) {
            end = add(end, [0.0, 1.0, 0.0]);
        }
        let towards = normalize(minus(end, old));
        movement = scale(towards, length(movement) / horizontal(towards));
        let slant = if in_hill { std::f32::consts::SQRT_2 } else { 1.0 };
        let mut new = add(old, scale(normalize(movement), left * slant as f64));
        let left = if len_sqr(minus(end, old)) <= len_sqr(minus(new, old)) {
            let over = horizontal(minus(end, new));
            new = end;
            over
        } else {
            0.0
        };
        self.minecart_move(i, minus(new, old), false);
        if in_hill {
            let next = self.get(Pos::new(cell(new[0]), cell(new[1]), cell(new[2])));
            if self.is_rail(next) && self.rests_in_dip(i, shape, next) {
                return 0.0;
            }
            // It never sinks below the line of the slope.
            let p = self.entities[i].pos;
            let short = length(minus(flat(p), flat(end)));
            let line = end[1] + if descends(movement, shape) { short } else { -short };
            if p[1] < line {
                self.set_entity_pos(i, [p[0], line, p[2]]);
            }
        }
        if length(minus(old, self.entities[i].pos)) < TINY && length(minus(old, new)) > TINY {
            self.entities[i].vel = [0.0; 3];
            0.0
        } else {
            // `setDeltaMovement` drops what is not finite: far out, a minecart can stand so near the
            // end that there is no way towards it.
            if movement.iter().all(|c| c.is_finite()) {
                self.entities[i].vel = movement;
            }
            left
        }
    }

    /// `restAtVShape`: a slow minecart comes to rest where a slope down meets the rail `next`
    /// going up.
    fn rests_in_dip(&mut self, i: usize, shape: &str, next: StateId) -> bool {
        let v = self.entities[i].vel;
        let next = self.rail_shape(next);
        let rests = len_sqr(v) < 0.005 && is_slope(next) && descends(v, shape) && !descends(v, next);
        if rests {
            self.entities[i].vel = [0.0; 3];
        }
        rests
    }

    /// `AbstractMinecart.move` with the experiment: a minecart that picks up what stopped it goes
    /// on to where it was going, and one a piston moves has to find its rail again.
    pub(super) fn new_minecart_move(&mut self, i: usize, delta: V, piston: bool) {
        let to = add(self.entities[i].pos, delta);
        self.entity_move_by(i, delta, piston);
        if self.new_push_and_pickup_entities(i) {
            let rest = minus(to, self.entities[i].pos);
            self.entity_move_by(i, rest, piston);
        }
        if piston {
            self.cart_mut(i).on_rails = false;
        }
    }

    /// `NewMinecartBehavior.pushAndPickupEntities`: whether it picked something up and pushed
    /// nothing after running into something.
    fn new_push_and_pickup_entities(&mut self, i: usize) -> bool {
        let picked_up = self.cart_pickup(i);
        let e = &self.entities[i];
        if !e.horizontal_collision && !e.vertical_collision {
            return false;
        }
        let pushed = self.cart_push(i);
        picked_up && !pushed
    }

    /// Whether entity `j` is one no minecart picks up by itself: a player, an iron golem or
    /// another minecart.
    fn never_picked_up(&self, j: usize) -> bool {
        self.is_player(j) || self.is_cart(j) || self.entity_type_id(j) == "minecraft:iron_golem"
    }

    /// `pickupEntities`: an empty plain minecart takes the first thing beside it that it can,
    /// however slow it goes.
    fn cart_pickup(&mut self, i: usize) -> bool {
        if self.cart(i).kind != CartKind::Minecart || !self.entities[i].passengers.is_empty() {
            return false;
        }
        let b = self.entities[i].aabb();
        let around = [b[0] - 0.2, b[1], b[2] - 0.2, b[3] + 0.2, b[4], b[5] + 0.2];
        let mut found = self.entities_in(&around, |e| self.pushable(e));
        found.retain(|&j| j != i && self.teams_push(i, j));
        for j in found {
            if !self.never_picked_up(j)
                && self.entities[i].passengers.is_empty()
                && self.entities[j].vehicle.is_none()
                && self.entity_start_riding(j, i, false)
            {
                return true;
            }
        }
        false
    }

    /// `pushEntities`: whether it pushed anything it touches.
    fn cart_push(&mut self, i: usize) -> bool {
        let b = self.entities[i].aabb();
        let e = 1.0e-7;
        let around = [b[0] - e, b[1] - e, b[2] - e, b[3] + e, b[4] + e, b[5] + e];
        let mut pushed = false;
        if self.cart(i).kind == CartKind::Minecart {
            let mut found = self.entities_in(&around, |e| self.pushable(e));
            found.retain(|&j| j != i && self.teams_push(i, j));
            for j in found {
                if self.never_picked_up(j)
                    || !self.entities[i].passengers.is_empty()
                    || self.entities[j].vehicle.is_some()
                {
                    self.entity_pushed_by(j, i);
                    pushed = true;
                }
            }
            return pushed;
        }
        let uid = self.entities[i].uid;
        for j in self.entities_in(&around, |e| matches!(e.kind, EntityKind::Minecart(_))) {
            if j != i && self.entities[j].vehicle != Some(uid) {
                self.minecart_push(j, i);
                pushed = true;
            }
        }
        pushed
    }
}
