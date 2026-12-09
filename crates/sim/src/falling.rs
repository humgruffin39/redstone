//! Falling blocks: sand, gravel, concrete powder, anvils and the dragon egg, as `FallingBlock`
//! and `FallingBlockEntity`, with the entity movement they use (`Entity.move`, `Shapes.collide`).

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::causes::{Via, What};
use crate::level::flag;
use crate::world;
use rdk_core::data::{StateId, Support, flags};
use rdk_core::{Dir, Pos};

/// `FallingBlockEntity`: half its width, and its height.
const HALF: f64 = 0.49;
const HEIGHT: f64 = 0.98;
const GRAVITY: f64 = 0.04;
const EPS: f64 = 1.0e-7;

/// A falling block entity.
#[derive(Clone, Debug)]
pub struct FallingBlock {
    pub uid: u64,
    pub state: StateId,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub time: u32,
    pub on_ground: bool,
    pub alive: bool,
    pub(crate) cause: crate::causes::Ctx,
}

type Aabb = [f64; 6];

fn cell(v: f64) -> i32 {
    v.floor() as i32
}

impl FallingBlock {
    fn aabb(&self) -> Aabb {
        let [x, y, z] = self.pos;
        [x - HALF, y, z - HALF, x + HALF, y + HEIGHT, z + HALF]
    }

    pub fn block_pos(&self) -> Pos {
        Pos::new(cell(self.pos[0]), cell(self.pos[1]), cell(self.pos[2]))
    }
}

/// `Shapes.collide` for one axis against boxes, as `VoxelShape.collideX` does for each.
fn collide_axis(axis: usize, b: &Aabb, boxes: &[Aabb], mut d: f64) -> f64 {
    let (o1, o2) = ((axis + 1) % 3, (axis + 2) % 3);
    for s in boxes {
        if d.abs() < EPS {
            return 0.0;
        }
        let overlaps = |o: usize| s[o] < b[o + 3] - EPS && s[o + 3] > b[o] + EPS;
        if !overlaps(o1) || !overlaps(o2) {
            continue;
        }
        if d > 0.0 && s[axis] >= b[axis + 3] - EPS {
            let nd = s[axis] - b[axis + 3];
            if nd >= -EPS {
                d = d.min(nd);
            }
        } else if d < 0.0 && s[axis + 3] <= b[axis] + EPS {
            let nd = s[axis + 3] - b[axis];
            if nd <= EPS {
                d = d.max(nd);
            }
        }
    }
    d
}

impl Sim {
    /// `FallingBlock.isFree`.
    pub(crate) fn is_free(&self, s: StateId) -> bool {
        self.is_air(s)
            || self.p.info(s).has_tag("minecraft:fire")
            || self.p.kind(s) == Kind::Liquid
            || self.p.has_flag(s, flags::REPLACEABLE)
    }

    /// `FallingBlock.tick`: falls if the block below is free.
    pub(crate) fn falling_tick(&mut self, s: StateId, pos: Pos) {
        if !self.is_free(self.get(pos.below())) || pos.y < world::MIN_Y {
            return;
        }
        let mut state = s;
        if self.p.has(s, P::Waterlogged) {
            state = self.p.with_flag(s, P::Waterlogged, false);
        }
        let left = self.fluid_left(pos);
        self.set_block(pos, left, flag::ALL);
        let uid = self.next_entity;
        self.next_entity += 1;
        let pos = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let e =
            FallingBlock { uid, state, pos, vel: [0.0; 3], time: 0, on_ground: false, alive: true, cause: self.ctx };
        self.falling.push(e);
    }

    /// The collision boxes of the blocks a moving box may touch, in world coordinates.
    fn colliders(&self, area: &Aabb) -> Vec<Aabb> {
        let mut out = Vec::new();
        for x in cell(area[0] - EPS) - 1..=cell(area[3] + EPS) + 1 {
            for y in cell(area[1] - EPS) - 1..=cell(area[4] + EPS) + 1 {
                for z in cell(area[2] - EPS) - 1..=cell(area[5] + EPS) + 1 {
                    let p = Pos::new(x, y, z);
                    let s = self.get(p);
                    let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                    let mut add = |b: &[f64; 6], d: [f64; 3]| {
                        let w = [
                            b[0] + fx + d[0],
                            b[1] + fy + d[1],
                            b[2] + fz + d[2],
                            b[3] + fx + d[0],
                            b[4] + fy + d[1],
                            b[5] + fz + d[2],
                        ];
                        if w[0] < area[3]
                            && w[3] > area[0]
                            && w[1] < area[4]
                            && w[4] > area[1]
                            && w[2] < area[5]
                            && w[5] > area[2]
                        {
                            out.push(w);
                        }
                    };
                    if self.p.kind(s) == Kind::MovingPiston {
                        if let Some(m) = self.bes.moving(p) {
                            let e = if m.extending { m.progress - 1.0 } else { 1.0 - m.progress } as f64;
                            let v = m.dir.vec();
                            let d = [v.x as f64 * e, v.y as f64 * e, v.z as f64 * e];
                            for b in self.p.data.boxes(m.moved).to_vec() {
                                add(&b, d);
                            }
                        }
                        continue;
                    }
                    for b in self.p.data.boxes(s).to_vec() {
                        add(&b, [0.0; 3]);
                    }
                }
            }
        }
        out
    }

    /// `Entity.move` for an entity that does not step up: returns the movement made.
    fn move_box(&self, b: &Aabb, delta: [f64; 3]) -> [f64; 3] {
        if delta == [0.0; 3] {
            return delta;
        }
        let swept = [
            b[0] + delta[0].min(0.0),
            b[1] + delta[1].min(0.0),
            b[2] + delta[2].min(0.0),
            b[3] + delta[0].max(0.0),
            b[4] + delta[1].max(0.0),
            b[5] + delta[2].max(0.0),
        ];
        let boxes = self.colliders(&swept);
        if boxes.is_empty() {
            return delta;
        }
        let order = if delta[0].abs() < delta[2].abs() { [1, 2, 0] } else { [1, 0, 2] };
        let mut done = [0.0; 3];
        for axis in order {
            if delta[axis] != 0.0 {
                let moved =
                    [b[0] + done[0], b[1] + done[1], b[2] + done[2], b[3] + done[0], b[4] + done[1], b[5] + done[2]];
                done[axis] = collide_axis(axis, &moved, &boxes, delta[axis]);
            }
        }
        done
    }

    /// Ticks the entities, in the order they were added, as `ServerLevel.entityTickList`.
    pub(crate) fn tick_entities(&mut self) {
        let n = self.falling.len();
        for i in 0..n {
            if self.falling[i].alive {
                let cause = self.falling[i].cause;
                let pos = self.falling[i].block_pos();
                let id = self.queued_node(cause, Via::Entity, pos, What::EntityTicked);
                let saved = self.enter((id, Via::Direct));
                self.falling_entity_tick(i);
                self.ctx = saved;
            }
        }
        self.falling.retain(|e| e.alive);
    }

    /// `FallingBlockEntity.tick`.
    fn falling_entity_tick(&mut self, i: usize) {
        let e = &mut self.falling[i];
        if self.p.is_air(e.state) {
            e.alive = false;
            return;
        }
        e.time += 1;
        e.vel[1] -= GRAVITY;
        let delta = e.vel;
        let b = e.aabb();
        let moved = self.move_box(&b, delta);
        let e = &mut self.falling[i];
        let len = moved[0] * moved[0] + moved[1] * moved[1] + moved[2] * moved[2];
        if len > EPS || delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2] - len < EPS {
            for a in 0..3 {
                e.pos[a] += moved[a];
            }
        }
        let x_hit = (delta[0] - moved[0]).abs() >= 1.0e-5;
        let z_hit = (delta[2] - moved[2]).abs() >= 1.0e-5;
        if delta[1].abs() > 0.0 {
            e.on_ground = delta[1] != moved[1] && delta[1] < 0.0;
        }
        if x_hit {
            e.vel[0] = 0.0;
        }
        if z_hit {
            e.vel[2] = 0.0;
        }
        let vertical = delta[1] != moved[1];
        let on_ground = e.on_ground;
        let state = e.state;
        let pos = e.block_pos();
        if vertical {
            // `restituteMovementAfterCollisions`: falling blocks do not bounce on their own, only on
            // bouncy blocks, which the simulator notes.
            let under = self.get(Pos::new(pos.x, cell(self.falling[i].pos[1] - 0.2), pos.z));
            let bounce = self.p.data.blocks[self.block(under) as usize].motion[3];
            if on_ground && bounce > 0.0 && -delta[1] > GRAVITY {
                self.note(pos, "a falling block bounces here, which the simulator does not copy");
            }
            self.falling[i].vel[1] = 0.0;
        }
        let speed = self.p.data.blocks[self.block(self.get(pos.below())) as usize].motion[1] as f64;
        let speed = if speed == 1.0 {
            speed
        } else {
            let under = self.get(Pos::new(pos.x, cell(self.falling[i].pos[1] - 0.5000001), pos.z));
            self.p.data.blocks[self.block(under) as usize].motion[1] as f64
        };
        if speed != 1.0 {
            self.falling[i].vel[0] *= speed;
            self.falling[i].vel[2] *= speed;
        }

        let concrete = self.p.kind(state) == Kind::ConcretePowder;
        let in_water = concrete && self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        if concrete && len > 1.0 {
            self.note(pos, "concrete powder falls fast enough to need a ray check, which the simulator skips");
        }
        if !on_ground && !in_water {
            let t = self.falling[i].time;
            if t > 100 && (pos.y <= world::MIN_Y || pos.y > world::MAX_Y) || t > 600 {
                self.note(pos, "a falling block gives up and drops as an item; the item is not simulated");
                self.falling[i].alive = false;
            }
        } else {
            let cur = self.get(pos);
            let v = &mut self.falling[i].vel;
            v[0] *= 0.7;
            v[1] *= -0.5;
            v[2] *= 0.7;
            if self.p.kind(cur) != Kind::MovingPiston {
                let may_replace = self.p.has_flag(cur, flags::REPLACEABLE);
                let continues = self.is_free(self.get(pos.below())) && (!concrete || !in_water);
                let survives = self.can_survive(state, pos) && !continues;
                self.falling[i].alive = false;
                if may_replace && survives {
                    let mut st = state;
                    if self.p.has(st, P::Waterlogged)
                        && self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
                    {
                        st = self.p.with_flag(st, P::Waterlogged, true);
                    }
                    if self.set_block(pos, st, flag::ALL) {
                        if concrete && self.should_solidify(pos, cur) {
                            let hard = self.concrete_of(state);
                            self.set_block(pos, hard, flag::ALL);
                        }
                    } else {
                        self.note(
                            pos,
                            "a falling block could not be placed and drops as an item; the item is not simulated",
                        );
                    }
                } else {
                    self.note(
                        pos,
                        "a falling block lands where it cannot stay and drops as an item; the item is not simulated",
                    );
                }
            }
        }
        let v = &mut self.falling[i].vel;
        let drag = 0.98f32 as f64;
        for a in v.iter_mut() {
            *a *= drag;
        }
    }

    /// `ConcretePowderBlock.shouldSolidify`.
    pub(crate) fn should_solidify(&self, pos: Pos, replaced: StateId) -> bool {
        self.is_water(replaced) || self.touches_liquid(pos)
    }

    fn is_water(&self, s: StateId) -> bool {
        self.fluid(s).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
    }

    /// `ConcretePowderBlock.touchesLiquid`, including its odd reading of the block below.
    pub(crate) fn touches_liquid(&self, pos: Pos) -> bool {
        for d in [Dir::Down, Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East] {
            if d == Dir::Down && !self.is_water(self.get(pos)) {
                continue;
            }
            let s = self.get(pos.offset(d));
            if self.is_water(s) && !self.sturdy(s, d.opposite(), Support::Full) {
                return true;
            }
        }
        false
    }

    /// The concrete a concrete powder hardens into.
    pub(crate) fn concrete_of(&self, powder: StateId) -> StateId {
        let id = self.p.info(powder).id.trim_end_matches("_powder").to_string();
        self.p.data.block_index(&id).map_or(powder, |b| self.p.data.blocks[b as usize].default_state)
    }

    /// Whether any entity's box overlaps the block at `pos`, for what the simulator cannot copy.
    pub(crate) fn entity_near(&self, pos: Pos) -> bool {
        self.falling.iter().any(|e| {
            let b = e.aabb();
            b[0] < (pos.x + 2) as f64
                && b[3] > (pos.x - 1) as f64
                && b[1] < (pos.y + 2) as f64
                && b[4] > (pos.y - 1) as f64
                && b[2] < (pos.z + 2) as f64
                && b[5] > (pos.z - 1) as f64
        })
    }

    /// The falling block entities alive now.
    pub fn falling_blocks(&self) -> &[FallingBlock] {
        &self.falling
    }
}
