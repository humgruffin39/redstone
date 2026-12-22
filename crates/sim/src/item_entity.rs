//! Dropped items, as `ItemEntity`: how they are thrown, fall, slide, float and get pushed by
//! water, merge with each other, and get picked up by hoppers. Throws draw from the level's
//! randomness, as the game's do.

use crate::Sim;
use crate::entity::{Aabb, EntityKind, cell, intersects};
use crate::world::Stack;
use rdk_core::{Dir, Pos};

/// `ItemEntity.LIFETIME`.
const LIFETIME: i32 = 6000;
/// `Hopper.SUCK_AABB`, relative to the hopper's block.
const SUCK: Aabb = [0.0, 0.6875, 0.0, 1.0, 2.0, 1.0];

impl Sim {
    /// `new ItemEntity(level, x, y, z, stack)`: it hops up with a little random sideways speed.
    pub(crate) fn spawn_item(&mut self, at: [f64; 3], stack: Stack, pickup_delay: i32) -> usize {
        let i = self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay }, at, [0.0, 0.2, 0.0]);
        // Its own generator: `bobOffs`, the yaw, then the sideways speed.
        let r = &mut self.entities[i].random;
        r.next_float();
        r.next_float();
        let vx = r.next_double() * 0.2 - 0.1;
        let vz = r.next_double() * 0.2 - 0.1;
        self.entities[i].vel = [vx, 0.2, vz];
        self.chance(Pos::new(cell(at[0]), cell(at[1]), cell(at[2])), "drops an item, whose sideways speed is drawn by chance");
        i
    }

    /// `new ItemEntity(level, x, y, z, stack, deltaX, deltaY, deltaZ)`: moving as given.
    pub(crate) fn spawn_item_moving(&mut self, at: [f64; 3], stack: Stack, vel: [f64; 3]) -> usize {
        let i = self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay: 0 }, at, vel);
        // Its own generator: `bobOffs` and the yaw.
        let r = &mut self.entities[i].random;
        r.next_float();
        r.next_float();
        i
    }

    /// `DefaultDispenseItemBehavior.spawnItem`: thrown from `from` toward `dir`, with `accuracy` 6
    /// as dispensers, droppers and crafters use.
    pub(crate) fn throw_item(&mut self, from: [f64; 3], dir: Dir, stack: Stack) {
        self.throw_item_with(from, dir, stack, 6);
    }

    /// `DefaultDispenseItemBehavior.spawnItem` with its `accuracy`.
    pub(crate) fn throw_item_with(&mut self, from: [f64; 3], dir: Dir, stack: Stack, accuracy: i32) {
        let mut at = from;
        at[1] -= if matches!(dir, Dir::Up | Dir::Down) { 0.125 } else { 0.15625 };
        let i = self.spawn_item(at, stack, 0);
        let step = Pos::new(0, 0, 0).offset(dir);
        let pow = self.random.next_double() * 0.1 + 0.2;
        let spread = 0.0172275 * accuracy as f64;
        let v = [
            self.random.triangle(step.x as f64 * pow, spread),
            self.random.triangle(0.2, spread),
            self.random.triangle(step.z as f64 * pow, spread),
        ];
        self.entities[i].vel = v;
        let p = Pos::new(cell(at[0]), cell(at[1]), cell(at[2]));
        self.chance(p, "throws an item, whose speed is drawn by chance");
    }

    /// `DispenserBlock.getDispensePosition`.
    pub(crate) fn dispense_position(pos: Pos, dir: Dir) -> [f64; 3] {
        let s = Pos::new(0, 0, 0).offset(dir);
        [
            pos.x as f64 + 0.5 + 0.7 * s.x as f64,
            pos.y as f64 + 0.5 + 0.7 * s.y as f64,
            pos.z as f64 + 0.5 + 0.7 * s.z as f64,
        ]
    }

    fn item_stack(&self, i: usize) -> Option<&Stack> {
        match &self.entities[i].kind {
            EntityKind::Item { stack, .. } => Some(stack),
            _ => None,
        }
    }

    /// `ItemEntity.tick`.
    pub(crate) fn item_tick(&mut self, i: usize) {
        if self.item_stack(i).is_none_or(|s| s.count == 0) {
            self.entities[i].alive = false;
            return;
        }
        // `Entity.baseTick`.
        self.handle_portal(i);
        self.fluid_interaction(i);
        self.burn_tick(i);
        if !self.entities[i].first_tick && self.entities[i].in_lava > 0.0 {
            self.entities[i].fall_distance *= 0.5;
        }
        // `checkBelowWorld`.
        if self.entities[i].pos[1] < (self.min_y() - 64) as f64 {
            self.entities[i].alive = false;
        }
        self.entities[i].first_tick = false;
        if !self.entities[i].alive {
            return;
        }
        if let EntityKind::Item { pickup_delay, .. } = &mut self.entities[i].kind
            && *pickup_delay > 0
            && *pickup_delay != 32767
        {
            *pickup_delay -= 1;
        }
        let old = self.entities[i].pos;
        let e = &mut self.entities[i];
        if e.in_water > 0.1f32 as f64 {
            fluid_movement(&mut e.vel, 0.99f32 as f64);
        } else if e.in_lava > 0.1f32 as f64 {
            fluid_movement(&mut e.vel, 0.95f32 as f64);
        } else {
            e.vel[1] -= e.gravity();
        }
        let b = self.entities[i].aabb();
        let inner = [b[0] + 1.0e-7, b[1] + 1.0e-7, b[2] + 1.0e-7, b[3] - 1.0e-7, b[4] - 1.0e-7, b[5] - 1.0e-7];
        self.entities[i].no_physics = !self.no_collision(&inner, &self.coll_ctx(i));
        if self.entities[i].no_physics {
            let [x, _, z] = self.entities[i].pos;
            self.move_towards_closest_space(i, x, (b[1] + b[4]) / 2.0, z);
        }
        let e = &self.entities[i];
        let still = e.on_ground && e.vel[0] * e.vel[0] + e.vel[2] * e.vel[2] <= 1.0e-5f32 as f64;
        if still && (e.ticks as i32).wrapping_add(self.entity_number(i)) % 4 != 0 {
            self.apply_effects_along(i);
        } else {
            self.entity_move(i, self.entities[i].vel);
            self.apply_block_effects(i);
            if !self.entities[i].alive {
                return;
            }
            let air = 0.98f32;
            let ground = if self.entities[i].on_ground { air * self.friction_below(i) } else { air };
            let v = &mut self.entities[i].vel;
            v[0] *= ground as f64;
            v[1] *= air as f64;
            v[2] *= ground as f64;
            if self.entities[i].on_ground && self.entities[i].vel[1] < 0.0 {
                self.entities[i].vel[1] *= -0.5;
            }
        }
        if !self.entities[i].alive {
            return;
        }
        let now = self.entities[i].pos;
        let moved = (0..3).any(|a| cell(old[a]) != cell(now[a]));
        let rate = if moved { 2 } else { 40 };
        if self.entities[i].ticks.is_multiple_of(rate) {
            self.merge_with_neighbours(i);
        }
        if let EntityKind::Item { age, .. } = &mut self.entities[i].kind
            && *age != -32768
        {
            *age += 1;
        }
        self.fluid_interaction(i);
        if let EntityKind::Item { age, .. } = self.entities[i].kind
            && age >= LIFETIME
        {
            self.entities[i].alive = false;
        }
    }

    /// `Entity.moveTowardsClosestSpace`: pushed out of a block toward the nearest open side.
    pub(crate) fn move_towards_closest_space(&mut self, i: usize, x: f64, y: f64, z: f64) {
        let pos = Pos::new(cell(x), cell(y), cell(z));
        let d = [x - pos.x as f64, y - pos.y as f64, z - pos.z as f64];
        let mut best = Dir::Up;
        let mut closest = f64::MAX;
        for dir in [Dir::North, Dir::South, Dir::West, Dir::East, Dir::Up] {
            let n = pos.offset(dir);
            if matches!(self.p.data.state(self.get(n)).collision, rdk_core::data::Collision::Block)
                && self.open_shulker_shape(n).is_none()
            {
                continue;
            }
            let step = Pos::new(0, 0, 0).offset(dir);
            let (axis, positive) = if step.x != 0 {
                (0, step.x > 0)
            } else if step.y != 0 {
                (1, step.y > 0)
            } else {
                (2, step.z > 0)
            };
            let o = if positive { 1.0 - d[axis] } else { d[axis] };
            if o < closest {
                closest = o;
                best = dir;
            }
        }
        // RANDOM: `float speed = this.random.nextFloat() * 0.2F + 0.1F`.
        let speed = (self.entities[i].random.next_float() * 0.2 + 0.1) as f64;
        self.chance(Pos::new(cell(x), cell(y), cell(z)), "pushes an entity out of a block at a speed drawn by chance");
        let step = Pos::new(0, 0, 0).offset(best);
        let v = self.entities[i].vel;
        let mut nv = [v[0] * 0.75, v[1] * 0.75, v[2] * 0.75];
        if step.x != 0 {
            nv[0] = step.x as f64 * speed;
        } else if step.y != 0 {
            nv[1] = step.y as f64 * speed;
        } else {
            nv[2] = step.z as f64 * speed;
        }
        self.entities[i].vel = nv;
    }

    /// `ItemEntity.isMergable`.
    fn mergable(&self, i: usize) -> bool {
        let e = &self.entities[i];
        match &e.kind {
            EntityKind::Item { stack, age, pickup_delay } => {
                e.alive && *pickup_delay != 32767 && *age != -32768 && *age < LIFETIME && stack.count < stack.max
            }
            _ => false,
        }
    }

    /// `ItemEntity.mergeWithNeighbours`.
    pub(crate) fn merge_with_neighbours(&mut self, i: usize) {
        if !self.mergable(i) {
            return;
        }
        let b = self.entities[i].aabb();
        let area = [b[0] - 0.5, b[1], b[2] - 0.5, b[3] + 0.5, b[4], b[5] + 0.5];
        let others = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Item { .. }));
        for j in others {
            if j == i || !self.mergable(j) {
                continue;
            }
            self.try_to_merge(i, j);
            if !self.entities[i].alive {
                break;
            }
        }
    }

    /// `ItemEntity.tryToMerge`: the smaller stack goes into the larger.
    fn try_to_merge(&mut self, i: usize, j: usize) {
        let (Some(a), Some(b)) = (self.item_stack(i).cloned(), self.item_stack(j).cloned()) else { return };
        if self.entities[i].target != self.entities[j].target || a.count + b.count > b.max || !a.same_kind(&b) {
            return;
        }
        let (to, from) = if b.count < a.count { (i, j) } else { (j, i) };
        let (ts, fs) = (self.item_stack(to).cloned().unwrap(), self.item_stack(from).cloned().unwrap());
        let delta = (ts.max.min(64) as i64 - ts.count as i64).min(fs.count as i64).max(0) as u32;
        let (f_delay, f_age) = match self.entities[from].kind {
            EntityKind::Item { pickup_delay, age, .. } => (pickup_delay, age),
            _ => return,
        };
        if let EntityKind::Item { stack, pickup_delay, age } = &mut self.entities[to].kind {
            stack.count += delta;
            *pickup_delay = (*pickup_delay).max(f_delay);
            *age = (*age).min(f_age);
        }
        if let EntityKind::Item { stack, .. } = &mut self.entities[from].kind {
            stack.count -= delta;
            if stack.count == 0 {
                self.entities[from].alive = false;
            }
        }
    }

    /// `HopperBlockEntity.entityInside`.
    pub(crate) fn hopper_entity_inside(&mut self, pos: Pos, i: usize) {
        if self.item_stack(i).is_none_or(|s| s.count == 0) {
            return;
        }
        let b = self.entities[i].aabb();
        let rel = [
            b[0] - pos.x as f64,
            b[1] - pos.y as f64,
            b[2] - pos.z as f64,
            b[3] - pos.x as f64,
            b[4] - pos.y as f64,
            b[5] - pos.z as f64,
        ];
        if intersects(&rel, &SUCK) {
            if self.hopper_try_move_with(pos, Some(i)) {
                self.count_at(crate::meter::Work::HopperTouched, pos);
            }
        }
    }

    /// `Containers.dropItemStack`: from a spot in the block drawn by chance, in stacks of 10 to 30
    /// tossed up at a speed drawn by chance.
    pub(crate) fn drop_item_stack(&mut self, at: [f64; 3], stack: Stack) {
        // `EntityTypes.ITEM.getWidth()`.
        let size = 0.25f32 as f64;
        let (range, half) = (1.0 - size, size / 2.0);
        let r = &mut self.random;
        let x = at[0].floor() + r.next_double() * range + half;
        let y = at[1].floor() + r.next_double() * range;
        let z = at[2].floor() + r.next_double() * range + half;
        let mut left = stack;
        while left.count > 0 {
            let n = (self.random.next_int(21) + 10) as u32;
            let part = Stack { count: n.min(left.count), ..left.clone() };
            left.count -= part.count;
            let i = self.spawn_item([x, y, z], part, 0);
            let spread = 0.11485000171139836;
            let r = &mut self.random;
            self.entities[i].vel = [r.triangle(0.0, spread), r.triangle(0.2, spread), r.triangle(0.0, spread)];
        }
        let p = Pos::new(cell(at[0]), cell(at[1]), cell(at[2]));
        self.chance(p, "drops items at a spot and speed drawn by chance");
    }

    /// Puts an item entity where `/summon` would, with the game's entity id `eid`, which decides
    /// on which ticks an item lying still checks the blocks it is in.
    pub fn summon_item(&mut self, at: [f64; 3], vel: [f64; 3], item: &str, count: u32, eid: u64) {
        let max = self.p.data.item(item).map_or(64, |i| i.max_stack);
        let stack = Stack { item: item.to_string(), count, max, components: None };
        let i = self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay: 0 }, at, vel);
        self.entities.renumber(i, eid);
    }

    /// Puts an item entity holding `stack`, components and all; returns its entity id.
    pub fn summon_stack(&mut self, at: [f64; 3], vel: [f64; 3], stack: Stack) -> u64 {
        let i = self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay: 0 }, at, vel);
        self.entities[i].uid
    }

    /// `HopperBlockEntity.getItemsAtAndAbove`.
    pub(crate) fn items_above_hopper(&self, pos: Pos) -> Vec<usize> {
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x + SUCK[0], y + SUCK[1], z + SUCK[2], x + SUCK[3], y + SUCK[4], z + SUCK[5]];
        self.entities_in(&area, |e| matches!(e.kind, EntityKind::Item { .. }))
    }

    /// The item entity's stack, to hand to a container, and what is left of it afterwards.
    pub(crate) fn take_item_entity(&mut self, i: usize) -> Option<Stack> {
        self.item_stack(i).cloned().filter(|s| s.count > 0)
    }

    pub(crate) fn set_item_entity(&mut self, i: usize, left: Option<Stack>) {
        match left {
            Some(st) => {
                if let EntityKind::Item { stack, .. } = &mut self.entities[i].kind {
                    *stack = st;
                }
            }
            None => {
                if let EntityKind::Item { stack, .. } = &mut self.entities[i].kind {
                    stack.count = 0;
                }
                self.entities[i].alive = false;
            }
        }
    }
}

/// `ItemEntity.setFluidMovement`.
fn fluid_movement(v: &mut [f64; 3], m: f64) {
    v[0] *= m;
    v[1] += if v[1] < 0.06f32 as f64 { 5.0e-4f32 as f64 } else { 0.0 };
    v[2] *= m;
}
