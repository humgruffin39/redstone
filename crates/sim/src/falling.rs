//! Falling blocks: sand, gravel, concrete powder, anvils and the dragon egg, as `FallingBlock`
//! and `FallingBlockEntity`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::entity::EntityKind;
use crate::level::flag;
use crate::world::{self, Stack};
use rdk_core::data::{StateId, Support, flags};
use rdk_core::{Dir, Pos};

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
        self.fall(s, pos);
    }

    /// `FallingBlockEntity.fall`: the block leaves its fluid behind and starts falling. Returns the
    /// falling entity.
    pub(crate) fn fall(&mut self, s: StateId, pos: Pos) -> usize {
        let mut state = s;
        if self.p.has(s, P::Waterlogged) {
            state = self.p.with_flag(s, P::Waterlogged, false);
        }
        let left = self.fluid_left(pos);
        self.set_block(pos, left, flag::ALL);
        let pos = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        self.add_entity(EntityKind::FallingBlock { state, time: 0, cancel_drop: false }, pos, [0.0; 3])
    }

    /// `FallingBlockEntity.disableDrop`.
    pub(crate) fn cancel_drop(&mut self, i: usize) {
        if let EntityKind::FallingBlock { cancel_drop, .. } = &mut self.entities[i].kind {
            *cancel_drop = true;
        }
    }

    /// `FallingBlockEntity.tick`.
    pub(crate) fn falling_entity_tick(&mut self, i: usize) {
        let EntityKind::FallingBlock { state, cancel_drop, .. } = self.entities[i].kind else { return };
        if self.p.is_air(state) {
            self.entities[i].alive = false;
            return;
        }
        if let EntityKind::FallingBlock { time, .. } = &mut self.entities[i].kind {
            *time += 1;
        }
        self.entities[i].vel[1] -= self.entities[i].gravity();
        self.entity_move(i, self.entities[i].vel);
        self.apply_block_effects(i);
        let pos = self.entities[i].block_pos();
        let concrete = self.p.kind(state) == Kind::ConcretePowder;
        let in_water = concrete && self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        let v = self.entities[i].vel;
        if concrete && v[0] * v[0] + v[1] * v[1] + v[2] * v[2] > 1.0 {
            self.note(pos, "concrete powder falls fast enough to need a ray check, which the simulator skips");
        }
        let time = match self.entities[i].kind {
            EntityKind::FallingBlock { time, .. } => time,
            _ => 0,
        };
        if !self.entities[i].on_ground && !in_water {
            if time > 100 && (pos.y <= world::MIN_Y || pos.y > world::MAX_Y) || time > 600 {
                self.drop_falling(i, state);
                self.entities[i].alive = false;
            }
        } else {
            let cur = self.get(pos);
            let v = &mut self.entities[i].vel;
            v[0] *= 0.7;
            v[1] *= -0.5;
            v[2] *= 0.7;
            if self.p.kind(cur) != Kind::MovingPiston && cancel_drop {
                self.entities[i].alive = false;
            } else if self.p.kind(cur) != Kind::MovingPiston {
                let may_replace = self.p.has_flag(cur, flags::REPLACEABLE);
                let continues = self.is_free(self.get(pos.below())) && (!concrete || !in_water);
                let survives = self.can_survive(state, pos) && !continues;
                self.entities[i].alive = false;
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
                        self.drop_falling(i, state);
                    }
                } else {
                    self.drop_falling(i, state);
                }
            }
        }
        let drag = 0.98f32 as f64;
        for a in self.entities[i].vel.iter_mut() {
            *a *= drag;
        }
    }

    /// `spawnAtLocation` with the falling block's item.
    fn drop_falling(&mut self, i: usize, state: StateId) {
        let item = self.p.info(state).item.clone();
        if item.is_empty() {
            return;
        }
        let max = self.p.data.item(&item).map_or(64, |it| it.max_stack);
        let at = self.entities[i].pos;
        self.spawn_item(at, Stack { item, count: 1, max, components: None }, 10);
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
}
