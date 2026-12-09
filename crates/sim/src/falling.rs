//! Falling blocks: sand, gravel, concrete powder, anvils and the dragon egg, as `FallingBlock`
//! and `FallingBlockEntity`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::entity::{ClipBlock, ClipFluid, EntityKind, intersects};
use crate::fluids::FluidKind;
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

    /// `FallingBlock.getDelayAfterPlace`: the dragon egg waits longer.
    pub(crate) fn falling_delay(&self, s: StateId) -> i32 {
        if self.p.info(s).is_a("DragonEggBlock") { 5 } else { 2 }
    }

    /// `FallingBlock.tick`: falls if the block below is free.
    pub(crate) fn falling_tick(&mut self, s: StateId, pos: Pos) {
        if self.is_free(self.get(pos.below())) && pos.y >= world::MIN_Y {
            let i = self.fall(s, pos);
            // `FallingBlock.falling`: an anvil hurts what it lands on.
            if self.p.info(s).is_a("AnvilBlock")
                && let EntityKind::FallingBlock { hurts, .. } = &mut self.entities[i].kind
            {
                *hurts = Some((2.0, 40));
            }
        }
    }

    /// `FallingBlockEntity.fall`: the entity is made, the block leaves its fluid behind, and the
    /// entity joins the level.
    pub(crate) fn fall(&mut self, s: StateId, pos: Pos) -> usize {
        let uid = self.new_entity_id();
        let state = if self.p.has(s, P::Waterlogged) { self.p.with_flag(s, P::Waterlogged, false) } else { s };
        let left = self.legacy_block(self.fluid(s));
        self.set_block(pos, left, flag::ALL);
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let kind = EntityKind::FallingBlock { state, time: 0, cancel_drop: false, hurts: None };
        self.add_entity_as(uid, kind, at, [0.0; 3])
    }

    /// `FallingBlockEntity.disableDrop`.
    pub(crate) fn cancel_drop(&mut self, i: usize) {
        if let EntityKind::FallingBlock { cancel_drop, .. } = &mut self.entities[i].kind {
            *cancel_drop = true;
        }
    }

    fn falling_state(&self, i: usize) -> StateId {
        match self.entities[i].kind {
            EntityKind::FallingBlock { state, .. } => state,
            _ => unreachable!("not a falling block"),
        }
    }

    /// `FallingBlockEntity.tick`.
    pub(crate) fn falling_entity_tick(&mut self, i: usize) {
        // `block` is read before the move, in which a cracking anvil changes the state it holds.
        let block = self.falling_state(i);
        if self.p.is_air(block) {
            self.entities[i].alive = false;
            return;
        }
        if let EntityKind::FallingBlock { time, .. } = &mut self.entities[i].kind {
            *time += 1;
        }
        self.entities[i].vel[1] += -self.entities[i].gravity();
        self.entity_move(i, self.entities[i].vel);
        self.apply_block_effects(i);
        if self.entities[i].alive {
            self.falling_settle(i, block);
        }
        let drag = 0.98f32 as f64;
        for a in self.entities[i].vel.iter_mut() {
            *a *= drag;
        }
    }

    /// The server half of `FallingBlockEntity.tick`: giving up after too long, or landing.
    /// `block` is the block as the tick began, whose `Fallable` hooks run and whose item drops.
    fn falling_settle(&mut self, i: usize, block: StateId) {
        let mut pos = self.entities[i].block_pos();
        let concrete = self.p.kind(self.falling_state(i)) == Kind::ConcretePowder;
        let mut stuck_in_water = concrete && self.is_water_tag(self.fluid_at(pos));
        if concrete && crate::entity::len_sqr(self.entities[i].vel) > 1.0 {
            let (from, to) = (self.entities[i].old_pos, self.entities[i].pos);
            let ctx = self.coll_ctx(i);
            if let Some(hit) = self.clip(from, to, ClipBlock::Collider, ClipFluid::SourceOnly, &ctx)
                && self.is_water_tag(self.fluid_at(hit))
            {
                pos = hit;
                stuck_in_water = true;
            }
        }
        let EntityKind::FallingBlock { time, cancel_drop, .. } = self.entities[i].kind else { return };
        if !self.entities[i].on_ground && !stuck_in_water {
            if time > 100 && (pos.y <= world::MIN_Y || pos.y > world::MAX_Y) || time > 600 {
                // `dropItem` is only ever cleared by a saved entity.
                self.drop_falling(i, block);
                self.entities[i].alive = false;
            }
            return;
        }
        let current = self.get(pos);
        let v = &mut self.entities[i].vel;
        *v = [v[0] * 0.7, v[1] * -0.5, v[2] * 0.7];
        if self.p.kind(current) == Kind::MovingPiston {
            return;
        }
        if cancel_drop {
            self.entities[i].alive = false;
            self.broken_after_fall(block, pos);
            return;
        }
        let state = self.falling_state(i);
        let may_replace = self.replaceable_by_falling(current);
        let continues = self.is_free(self.get(pos.below())) && (!concrete || !stuck_in_water);
        let survives = self.can_survive(state, pos) && !continues;
        if !(may_replace && survives) {
            self.entities[i].alive = false;
            self.broken_after_fall(block, pos);
            self.drop_falling(i, block);
            return;
        }
        let mut state = state;
        if self.p.has(state, P::Waterlogged)
            && self.fluid_at(pos).is_some_and(|f| f.kind == FluidKind::Water && f.source)
        {
            state = self.p.with_flag(state, P::Waterlogged, true);
            if let EntityKind::FallingBlock { state: held, .. } = &mut self.entities[i].kind {
                *held = state;
            }
        }
        if self.set_block(pos, state, flag::ALL) {
            self.entities[i].alive = false;
            // `Fallable.onLand`: concrete powder hardens; an anvil only sounds.
            if concrete && self.should_solidify(pos, current) {
                let hard = self.concrete_of(block);
                self.set_block(pos, hard, flag::ALL);
            }
            // A falling block only carries block entity data when a command gave it some.
        } else {
            self.entities[i].alive = false;
            self.broken_after_fall(block, pos);
            self.drop_falling(i, block);
        }
    }

    /// `Fallable.onBrokenAfterFall`: anvils only sound, and the other blocks the simulator lets
    /// fall do nothing.
    fn broken_after_fall(&mut self, _block: StateId, _pos: Pos) {}

    /// `BlockState.canBeReplaced` with the `DirectionalPlaceContext` a landing block uses: an
    /// empty hand, placing downward.
    pub(crate) fn replaceable_by_falling(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        if info.is_a("MultifaceBlock") {
            // `!context.getItemInHand().is(this.asItem())`, and the hand is empty.
            return true;
        }
        if info.is_a("PitcherCropBlock") || info.is_a("ScaffoldingBlock") || info.is_a("SlabBlock") {
            return false;
        }
        if info.is_a("SnowLayerBlock") {
            return self.p.int(s, P::Layers) == 1;
        }
        if info.is_a("VineBlock") {
            // The clicked block is the vine itself.
            let faces = ["up", "north", "south", "west", "east"];
            let count = faces.iter().filter(|f| self.p.data.get(s, f) == Some("true")).count();
            return count < faces.len();
        }
        self.p.has_flag(s, flags::REPLACEABLE)
    }

    /// `Entity.spawnAtLocation` with the falling block's item.
    fn drop_falling(&mut self, i: usize, block: StateId) {
        let item = self.p.info(block).item.clone();
        if item.is_empty() {
            return;
        }
        let max = self.p.data.item(&item).map_or(64, |it| it.max_stack);
        let at = self.entities[i].pos;
        self.spawn_item(at, Stack { item, count: 1, max, components: None }, 10);
    }

    /// `FallingBlockEntity.causeFallDamage`: there are no mobs to hurt, but an anvil may crack.
    pub(crate) fn falling_fall_damage(&mut self, i: usize, fall: f64) {
        let EntityKind::FallingBlock { state, hurts: Some((per, max)), .. } = self.entities[i].kind else { return };
        let n = (fall - 1.0).ceil() as i32;
        if n < 0 {
            return;
        }
        let damage = ((n as f32 * per).floor() as i32).min(max) as f32;
        if self.p.info(state).has_tag("minecraft:anvil") && damage > 0.0 {
            // RANDOM: `this.random.nextFloat() < 0.05F + fallDistanceInt * 0.05F`; the smallest
            // draw, 0, always passes.
            let draw = 0.0f32;
            let pos = self.entities[i].block_pos();
            self.note(pos, "a falling anvil cracks by chance; the simulator always cracks it");
            if draw < 0.05f32 + n as f32 * 0.05f32 {
                let cracked = self.anvil_damage(state);
                if let EntityKind::FallingBlock { state, cancel_drop, .. } = &mut self.entities[i].kind {
                    match cracked {
                        Some(s) => *state = s,
                        None => *cancel_drop = true,
                    }
                }
            }
        }
    }

    /// `AnvilBlock.damage`: the next more damaged anvil, facing the same way, or none.
    fn anvil_damage(&self, s: StateId) -> Option<StateId> {
        let next = match self.p.info(s).id.as_str() {
            "minecraft:anvil" => "minecraft:chipped_anvil",
            "minecraft:chipped_anvil" => "minecraft:damaged_anvil",
            _ => return None,
        };
        let b = self.p.data.block_index(next)?;
        let base = self.p.data.blocks[b as usize].default_state;
        Some(self.p.with_dir(base, P::Facing, self.p.dir(s, P::Facing)))
    }

    /// `Level.isUnobstructed(state, pos, context)`: no entity that blocks building, which among
    /// the simulator's entities is a falling block, meets the state's collision shape here.
    pub(crate) fn unobstructed(&self, s: StateId, pos: Pos) -> bool {
        let o = [pos.x as f64, pos.y as f64, pos.z as f64];
        let boxes: Vec<[f64; 6]> = self
            .p
            .data
            .boxes(s)
            .iter()
            .map(|b| [b[0] + o[0], b[1] + o[1], b[2] + o[2], b[3] + o[0], b[4] + o[1], b[5] + o[2]])
            .collect();
        !self.entities.iter().any(|e| {
            e.alive
                && matches!(e.kind, EntityKind::FallingBlock { .. })
                && boxes.iter().any(|b| intersects(b, &e.aabb()))
        })
    }

    /// `ConcretePowderBlock.shouldSolidify`.
    pub(crate) fn should_solidify(&self, pos: Pos, replaced: StateId) -> bool {
        self.is_water(replaced) || self.touches_liquid(pos)
    }

    fn is_water(&self, s: StateId) -> bool {
        self.is_water_tag(self.fluid(s))
    }

    /// `FluidState.is(FluidTags.WATER)`.
    fn is_water_tag(&self, f: Option<crate::fluids::Fluid>) -> bool {
        f.is_some_and(|f| f.kind == FluidKind::Water)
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
