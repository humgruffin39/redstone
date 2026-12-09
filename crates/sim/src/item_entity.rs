//! Dropped items, as `ItemEntity`: how they are thrown, fall, slide, float and get pushed by
//! water, merge with each other, and get picked up by hoppers. Throws draw from the simulator's
//! seeded randomness, as the game's do from its own.

use crate::Sim;
use crate::blocks::Kind;
use crate::entity::{Aabb, EntityKind, cell, intersects};
use crate::world::Stack;
use rdk_core::{Dir, Pos};

/// `ItemEntity.LIFETIME`.
const LIFETIME: i32 = 6000;
/// `Hopper.SUCK_AABB`, relative to the hopper's block.
const SUCK: Aabb = [0.0, 0.6875, 0.0, 1.0, 2.0, 1.0];

impl Sim {
    fn next_double(&mut self) -> f64 {
        (self.rng.below(1 << 53) as f64) / (1u64 << 53) as f64
    }

    /// `RandomSource.triangle`.
    fn triangle(&mut self, mean: f64, spread: f64) -> f64 {
        mean + spread * (self.next_double() - self.next_double())
    }

    /// `new ItemEntity(level, x, y, z, stack)`: it hops up with a little random sideways speed.
    pub(crate) fn spawn_item(&mut self, at: [f64; 3], stack: Stack, pickup_delay: i32) -> usize {
        let vx = self.next_double() * 0.2 - 0.1;
        let vz = self.next_double() * 0.2 - 0.1;
        self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay }, at, [vx, 0.2, vz])
    }

    /// `DefaultDispenseItemBehavior.spawnItem`: thrown from `from` toward `dir`, with `accuracy` 6
    /// as dispensers, droppers and crafters use.
    pub(crate) fn throw_item(&mut self, from: [f64; 3], dir: Dir, stack: Stack) {
        let mut at = from;
        at[1] -= if matches!(dir, Dir::Up | Dir::Down) { 0.125 } else { 0.15625 };
        let i = self.spawn_item(at, stack, 0);
        let step = Pos::new(0, 0, 0).offset(dir);
        let pow = self.next_double() * 0.1 + 0.2;
        let spread = 0.0172275 * 6.0;
        let v = [
            self.triangle(step.x as f64 * pow, spread),
            self.triangle(0.2, spread),
            self.triangle(step.z as f64 * pow, spread),
        ];
        self.entities[i].vel = v;
        let p = Pos::new(cell(at[0]), cell(at[1]), cell(at[2]));
        self.note(p, "throws an item; where it lands is drawn from the simulator's seeded randomness");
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
        self.fluid_interaction(i);
        self.entities[i].first_tick = false;
        if let EntityKind::Item { pickup_delay, .. } = &mut self.entities[i].kind
            && *pickup_delay > 0
            && *pickup_delay != 32767
        {
            *pickup_delay -= 1;
        }
        let old = self.entities[i].pos;
        let e = &mut self.entities[i];
        if e.in_water > 0.1 {
            fluid_movement(&mut e.vel, 0.99f32 as f64);
        } else if e.in_lava > 0.1 {
            fluid_movement(&mut e.vel, 0.95f32 as f64);
        } else {
            e.vel[1] -= e.gravity();
        }
        let b = self.entities[i].aabb();
        let inner = [b[0] + 1.0e-7, b[1] + 1.0e-7, b[2] + 1.0e-7, b[3] - 1.0e-7, b[4] - 1.0e-7, b[5] - 1.0e-7];
        self.entities[i].no_physics = !self.no_collision(&inner);
        if self.entities[i].no_physics {
            let [x, _, z] = self.entities[i].pos;
            self.move_towards_closest_space(i, x, (b[1] + b[4]) / 2.0, z);
        }
        let e = &self.entities[i];
        let still = e.on_ground && e.vel[0] * e.vel[0] + e.vel[2] * e.vel[2] <= 1.0e-5f32 as f64;
        if still && !(e.ticks as u64 + e.uid).is_multiple_of(4) {
            self.apply_block_effects(i);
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
        if self.entities[i].ticks.is_multiple_of(rate) && self.mergable(i) {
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
    fn move_towards_closest_space(&mut self, i: usize, x: f64, y: f64, z: f64) {
        let pos = Pos::new(cell(x), cell(y), cell(z));
        let d = [x - pos.x as f64, y - pos.y as f64, z - pos.z as f64];
        let mut best = Dir::Up;
        let mut closest = f64::MAX;
        for dir in [Dir::North, Dir::South, Dir::West, Dir::East, Dir::Up] {
            let n = self.get(pos.offset(dir));
            if matches!(self.p.data.state(n).collision, rdk_core::data::Collision::Block) {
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
        let speed = (self.next_double() as f32 * 0.2 + 0.1) as f64;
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
    fn merge_with_neighbours(&mut self, i: usize) {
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
        if a.count + b.count > b.max || !a.same_kind(&b) {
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

    /// `Entity.applyEffectsFromBlocks`: `entityInside` of the blocks the entity is in.
    pub(crate) fn apply_block_effects(&mut self, i: usize) {
        // `isAffectedByBlocks`: an entity being pushed out of a block touches nothing.
        if self.entities[i].no_physics {
            return;
        }
        let b = self.entities[i].aabb();
        let inner = [b[0] + 1.0e-5, b[1] + 1.0e-5, b[2] + 1.0e-5, b[3] - 1.0e-5, b[4] - 1.0e-5, b[5] - 1.0e-5];
        for x in cell(inner[0])..=cell(inner[3]) {
            for y in cell(inner[1])..=cell(inner[4]) {
                for z in cell(inner[2])..=cell(inner[5]) {
                    if !self.entities[i].alive {
                        return;
                    }
                    let p = Pos::new(x, y, z);
                    let s = self.get(p);
                    match self.p.kind(s) {
                        Kind::Hopper => self.hopper_entity_inside(p, i),
                        Kind::PressurePlate => {
                            let old = self.own_signal(s, p);
                            if old == 0 {
                                self.plate_check(s, p, old);
                            }
                        }
                        _ => {
                            let info = self.p.info(s);
                            if info.is_a("TripWireBlock") || info.is_a("WebBlock") || info.is_a("BubbleColumnBlock") {
                                self.note(p, "an entity is inside a block whose effect on it is not simulated");
                            }
                        }
                    }
                }
            }
        }
    }

    /// `HopperBlockEntity.entityInside`.
    fn hopper_entity_inside(&mut self, pos: Pos, i: usize) {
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
            self.hopper_try_move_with(pos, Some(i));
        }
    }

    /// Puts an item entity where `/summon` would, with the game's entity id `eid`, which decides
    /// on which ticks an item lying still checks the blocks it is in.
    pub fn summon_item(&mut self, at: [f64; 3], vel: [f64; 3], item: &str, count: u32, eid: u64) {
        let max = self.p.data.item(item).map_or(64, |i| i.max_stack);
        let stack = Stack { item: item.to_string(), count, max, components: None };
        let i = self.add_entity(EntityKind::Item { stack, age: 0, pickup_delay: 0 }, at, vel);
        self.entities[i].uid = eid;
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
