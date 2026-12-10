//! The world's core mechanics: setting blocks, neighbour and shape updates, ticks and events.
//! Mirrors `Level`, `ServerLevel`, `LevelChunk.setBlockState` and `CollectingNeighborUpdater`.

use crate::blocks::Kind;
use crate::causes::{Via, What};
use crate::ticks::Tick;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::{self, Data};
use crate::{BlockEvent, Phase, Sim};
use rdk_core::data::{StateId, flags};
use rdk_core::{Dir, Pos};

/// `Block.UPDATE_*` flags.
pub mod flag {
    pub const NEIGHBORS: u32 = 1;
    pub const CLIENTS: u32 = 2;
    /// `UPDATE_INVISIBLE`: only for clients.
    pub const INVISIBLE: u32 = 4;
    pub const IMMEDIATE: u32 = 8;
    pub const KNOWN_SHAPE: u32 = 16;
    pub const SUPPRESS_DROPS: u32 = 32;
    pub const MOVE_BY_PISTON: u32 = 64;
    pub const SKIP_SHAPE_UPDATE_ON_WIRE: u32 = 128;
    pub const SKIP_BLOCK_ENTITY_SIDEEFFECTS: u32 = 256;
    pub const SKIP_ON_PLACE: u32 = 512;
    pub const ALL: u32 = 3;
}

/// The limit on recursive shape updates, as `Block.UPDATE_LIMIT`.
pub const UPDATE_LIMIT: i32 = 512;

/// `ExperienceOrb.getExperienceValue`.
pub(crate) fn experience_value(amount: i32) -> i32 {
    [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3].into_iter().find(|&v| amount >= v).unwrap_or(1)
}

/// The experience a block drops, as the `IntProvider` kinds it uses.
#[derive(Clone, Copy)]
enum Xp {
    /// `ConstantInt`.
    Constant(i32),
    /// `UniformInt`, its least and greatest values.
    Uniform(i32, i32),
}

/// An `IntProvider` as the data gives a block's field: `ConstantInt` or `UniformInt`.
fn xp_range(v: Option<&serde_json::Value>) -> Option<Xp> {
    let v = v?;
    let int = |k: &str| v.get(k).and_then(serde_json::Value::as_i64).map(|n| n as i32);
    match int("value") {
        Some(n) => Some(Xp::Constant(n)),
        None => Some(Xp::Uniform(int("minInclusive")?, int("maxInclusive")?)),
    }
}

/// `NeighborUpdater.UPDATE_ORDER`.
pub const UPDATE_ORDER: [Dir; 6] = [Dir::West, Dir::East, Dir::Down, Dir::Up, Dir::North, Dir::South];

/// `BlockBehaviour.UPDATE_SHAPE_ORDER`.
pub const SHAPE_ORDER: [Dir; 6] = [Dir::West, Dir::East, Dir::North, Dir::South, Dir::Down, Dir::Up];

/// A queued neighbour update, as the records in `CollectingNeighborUpdater`.
#[derive(Clone, Debug)]
pub enum Update {
    Shape { dir: Dir, state: StateId, pos: Pos, from: Pos, flags: u32, limit: i32 },
    Simple { pos: Pos, block: u32 },
    Full { state: StateId, pos: Pos, block: u32, moved: bool },
    Multi { source: Pos, block: u32, skip: Option<Dir>, idx: usize },
}

impl Sim {
    pub(crate) fn block(&self, s: StateId) -> u32 {
        self.p.block(s)
    }

    pub(crate) fn is(&self, s: StateId, block: u32) -> bool {
        self.p.block(s) == block
    }

    pub(crate) fn air(&self) -> StateId {
        self.p.t.air
    }

    pub(crate) fn is_air(&self, s: StateId) -> bool {
        self.p.is_air(s)
    }

    pub(crate) fn has_be(&self, s: StateId) -> bool {
        self.p.has_flag(s, flags::BLOCK_ENTITY)
    }

    /// `Level.setBlock`. Returns whether the block changed.
    pub(crate) fn set_block(&mut self, pos: Pos, state: StateId, fl: u32) -> bool {
        self.set_block_limit(pos, state, fl, UPDATE_LIMIT)
    }

    pub(crate) fn set_block_limit(&mut self, pos: Pos, state: StateId, fl: u32, limit: i32) -> bool {
        if !world::in_bounds(pos) {
            return false;
        }
        let before = self.world.get(pos);
        if before == state {
            return false;
        }
        let id = self.change_node(pos, before, state);
        let saved = self.enter((id, Via::Direct));
        let done = self.set_block_in(pos, state, fl, limit, id);
        self.ctx = saved;
        done
    }

    fn set_block_in(&mut self, pos: Pos, state: StateId, fl: u32, limit: i32, id: Option<u32>) -> bool {
        let Some(old) = self.chunk_set(pos, state, fl) else { return false };
        let now = self.get(pos);
        if now == state {
            if fl & flag::CLIENTS != 0 {
                // `ServerLevel.sendBlockUpdated`.
                self.path_types.get_mut().invalidate(pos);
            }
            if fl & flag::NEIGHBORS != 0 {
                self.update_neighbors_at(pos, self.block(old));
                if self.p.has_flag(state, flags::ANALOG) {
                    self.update_neighbour_for_output_signal(pos, self.block(state));
                }
            }
            if fl & flag::KNOWN_SHAPE == 0 && limit > 0 {
                let nf = fl & !(flag::NEIGHBORS | flag::SUPPRESS_DROPS);
                self.update_indirect_neighbour_shapes(old, pos, nf, limit - 1);
                self.update_neighbour_shapes(state, pos, nf, limit - 1);
                self.update_indirect_neighbour_shapes(state, pos, nf, limit - 1);
            }
            self.record(pos, old, now, id);
        }
        true
    }

    /// `LevelChunk.setBlockState`: stores the state and runs removal and placement side effects.
    fn chunk_set(&mut self, pos: Pos, state: StateId, fl: u32) -> Option<StateId> {
        let old = self.world.get(pos);
        if old == state {
            return None;
        }
        self.world.set(pos, state);
        let new_block = self.block(state);
        let changed = self.block(old) != new_block;
        let moved = fl & flag::MOVE_BY_PISTON != 0;
        if changed && self.has_be(old) && !self.keeps_block_entity(state, old) {
            if fl & flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS == 0 {
                self.pre_remove_side_effects(pos, old);
            }
            self.bes.remove(pos);
        }
        let rail = matches!(self.p.kind(state), Kind::Rail | Kind::PoweredRail | Kind::DetectorRail);
        if (changed || rail) && (fl & flag::NEIGHBORS != 0 || moved) {
            self.affect_neighbors_after_removal(old, pos, moved);
        }
        if self.block(self.world.get(pos)) != new_block {
            return None;
        }
        if fl & flag::SKIP_ON_PLACE == 0 {
            self.on_place(state, pos, old, moved);
        }
        if self.has_be(state) && self.block(self.world.get(pos)) == new_block && self.bes.get(pos).is_none() {
            self.new_block_entity(pos, state);
        }
        Some(old)
    }

    /// `EntityBlock.newBlockEntity` for the blocks the simulator models.
    pub(crate) fn new_block_entity(&mut self, pos: Pos, state: StateId) {
        let info = self.p.info(state);
        let data = match self.p.kind(state) {
            Kind::MovingPiston => return,
            Kind::Comparator => Data::Comparator { output: 0 },
            _ if info.is_a("EndGatewayBlock") => Data::Gateway { cooldown: 0 },
            _ if info.is_a("SculkSensorBlock") || info.is_a("SculkShriekerBlock") => Data::Listener(Box::default()),
            _ => match container_size(info) {
                Some(size) => Data::Container(world::Inventory::new(size)),
                None => Data::Other,
            },
        };
        let ticks = info.ticker;
        self.bes.add(pos, data, None, ticks);
        if let Some(be) = self.bes.get_mut(pos) {
            be.cause = self.ctx;
        }
    }

    /// `BlockEntity.preRemoveSideEffects`.
    fn pre_remove_side_effects(&mut self, pos: Pos, old: StateId) {
        let data = self.bes.get(pos).map(|b| b.data.clone());
        match data {
            Some(Data::Moving(_)) => self.final_tick(pos),
            Some(Data::Container(inv)) if !inv.is_empty() => self.note(pos, "its items spill out"),
            // `SculkShriekerBlockEntity.preRemoveSideEffects`.
            Some(Data::Listener(_)) if self.p.data.get(old, "shrieking") == Some("true") => self.shrieker_try_respond(pos),
            _ => {}
        }
    }

    /// `Level.removeBlock`.
    pub(crate) fn remove_block(&mut self, pos: Pos, moved: bool) -> bool {
        let fl = flag::ALL | if moved { flag::MOVE_BY_PISTON } else { 0 };
        let fluid = self.fluid_left(pos);
        self.set_block(pos, fluid, fl)
    }

    /// `Level.destroyBlock` with no entity breaking the block.
    pub(crate) fn destroy_block(&mut self, pos: Pos, drop: bool, limit: i32) -> bool {
        self.destroy_block_by(pos, drop, None, limit)
    }

    /// `Level.destroyBlock`, by `breaker`.
    pub(crate) fn destroy_block_by(&mut self, pos: Pos, drop: bool, breaker: Option<Source>, limit: i32) -> bool {
        let s = self.get(pos);
        if self.is_air(s) {
            return false;
        }
        if drop {
            self.drop_resources_with(pos, s, None, breaker.is_some());
        }
        let fluid = self.fluid_left(pos);
        let destroyed = self.set_block_limit(pos, fluid, flag::ALL, limit);
        if destroyed {
            self.game_event_at(GameEvent::BlockDestroy, pos, Context::of(breaker, Some(s)));
        }
        destroyed
    }


    /// `BlockBehaviour.spawnAfterBreak` of the classes that override it, broken with no tool:
    /// experience, whose amount is drawn from the level's generator, and silverfish. The
    /// simulator has neither orbs nor silverfish, so both are noted.
    pub(crate) fn spawn_after_break(&mut self, s: StateId, pos: Pos, xp: bool) {
        let p = self.p.clone();
        let info = p.info(s);
        let Some(class) = info.declarer("spawnAfterBreak") else { return };
        let range = match class {
            "InfestedBlock" => {
                // `spawnInfestation`; an empty tool has no enchantment that prevents it.
                if self.p.data.settings.game_rule("block_drops") != Some("false") {
                    self.note(pos, "an infested block lets out a silverfish, which the simulator does not have");
                }
                return;
            }
            _ if !xp => return,
            "RedStoneOreBlock" => Some(Xp::Uniform(1, 5)),
            "SculkSensorBlock" | "SculkShriekerBlock" => Some(Xp::Constant(5)),
            "DropExperienceBlock" | "SculkCatalystBlock" => xp_range(info.fields.get("xpRange")),
            "SpawnerBlock" => {
                // RANDOM: `15 + random.nextInt(15) + random.nextInt(15)`.
                let mut n = 15 + self.random.next_int(15);
                n += self.random.next_int(15);
                self.pop_experience(pos, n);
                return;
            }
            _ => return,
        };
        // `tryDropExperience`: `processBlockExperience` keeps the amount for an empty tool.
        let n = match range {
            Some(Xp::Constant(n)) => n,
            // RANDOM: `UniformInt.sample`, `Mth.randomBetweenInclusive`.
            Some(Xp::Uniform(lo, hi)) => self.random.next_int_between(lo, hi),
            None => {
                self.note(pos, "the block drops experience by a kind of range the simulator does not copy");
                return;
            }
        };
        if n > 0 {
            self.pop_experience(pos, n);
        }
    }

    /// `Block.popExperience`.
    fn pop_experience(&mut self, pos: Pos, n: i32) {
        if self.p.data.settings.game_rule("block_drops") != Some("false") {
            self.award_experience(pos, n);
        }
    }

    /// `ExperienceOrb.award`: the amount in orbs of the game's sizes, each first trying to merge
    /// into an orb near by. There are none, so each makes an orb, which is noted.
    pub(crate) fn award_experience(&mut self, pos: Pos, mut n: i32) {
        while n > 0 {
            n -= experience_value(n);
            // RANDOM: `tryMergeToExisting`: `level.getRandom().nextInt(40)`.
            self.random.next_int(40);
        }
        self.note(pos, "drops experience orbs, which the simulator does not have");
    }

    /// The state a broken block leaves behind: its fluid, or air.
    pub(crate) fn fluid_left(&mut self, pos: Pos) -> StateId {
        self.legacy_block(self.fluid_at(pos))
    }

    /// `Block.updateOrDestroy`.
    pub(crate) fn update_or_destroy(&mut self, old: StateId, new: StateId, pos: Pos, fl: u32, limit: i32) {
        if new != old {
            if self.is_air(new) {
                self.destroy_block(pos, fl & flag::SUPPRESS_DROPS == 0, limit);
            } else {
                self.set_block_limit(pos, new, fl & !flag::SUPPRESS_DROPS, limit);
            }
        }
    }

    /// `Block.updateFromNeighbourShapes`.
    pub(crate) fn update_from_neighbour_shapes(&mut self, state: StateId, pos: Pos) -> StateId {
        let mut s = state;
        for d in SHAPE_ORDER {
            let n = pos.offset(d);
            let ns = self.get(n);
            s = self.update_shape(s, pos, d, n, ns);
        }
        s
    }

    /// `BlockState.updateNeighbourShapes`.
    pub(crate) fn update_neighbour_shapes(&mut self, state: StateId, pos: Pos, fl: u32, limit: i32) {
        for d in SHAPE_ORDER {
            self.neighbor_shape_changed(d.opposite(), pos.offset(d), pos, state, fl, limit);
        }
    }

    /// `Level.updateNeighbourForOutputSignal`.
    pub(crate) fn update_neighbour_for_output_signal(&mut self, pos: Pos, block: u32) {
        for d in Dir::HORIZONTAL {
            let mut at = pos.offset(d);
            let mut s = self.get(at);
            if self.is(s, self.p.t.comparator) {
                self.neighbor_changed_full(s, at, block, false);
            } else if self.conductor(s) {
                at = at.offset(d);
                s = self.get(at);
                if self.is(s, self.p.t.comparator) {
                    self.neighbor_changed_full(s, at, block, false);
                }
            }
        }
    }

    pub(crate) fn update_neighbors_at(&mut self, pos: Pos, block: u32) {
        self.add_and_run(Update::Multi { source: pos, block, skip: None, idx: 0 });
    }

    pub(crate) fn update_neighbors_except(&mut self, pos: Pos, block: u32, skip: Dir) {
        let idx = if UPDATE_ORDER[0] == skip { 1 } else { 0 };
        self.add_and_run(Update::Multi { source: pos, block, skip: Some(skip), idx });
    }

    pub(crate) fn neighbor_changed(&mut self, pos: Pos, block: u32) {
        self.add_and_run(Update::Simple { pos, block });
    }

    pub(crate) fn neighbor_changed_full(&mut self, state: StateId, pos: Pos, block: u32, moved: bool) {
        self.add_and_run(Update::Full { state, pos, block, moved });
    }

    /// `Level.neighborShapeChanged`: `pos` hears that `from`, toward `dir`, became `state`.
    pub(crate) fn neighbor_shape_changed(
        &mut self,
        dir: Dir,
        pos: Pos,
        from: Pos,
        state: StateId,
        fl: u32,
        limit: i32,
    ) {
        self.add_and_run(Update::Shape { dir, state, pos, from, flags: fl, limit });
    }

    fn add_and_run(&mut self, u: Update) {
        let running = self.up.count > 0;
        let too_many = self.up.count >= self.rules.max_chained;
        self.up.count += 1;
        if !too_many {
            let entry = (u, self.ctx);
            if running { self.up.added.push(entry) } else { self.up.stack.push(entry) }
        } else if self.up.count - 1 == self.rules.max_chained {
            let at = match u {
                Update::Shape { pos, .. } | Update::Simple { pos, .. } | Update::Full { pos, .. } => pos,
                Update::Multi { source, .. } => source,
            };
            self.note(at, "too many chained neighbour updates; the game skips the rest");
        }
        if !running {
            self.run_updates();
        }
    }

    fn run_updates(&mut self) {
        while !self.up.stack.is_empty() || !self.up.added.is_empty() {
            while let Some(u) = self.up.added.pop() {
                self.up.stack.push(u);
            }
            loop {
                if !self.run_next() {
                    self.up.stack.pop();
                    break;
                }
                if !self.up.added.is_empty() {
                    break;
                }
            }
        }
        self.up.stack.clear();
        self.up.added.clear();
        self.up.count = 0;
    }

    /// Runs one step of the update on top of the stack; false when it is finished.
    fn run_next(&mut self) -> bool {
        let (top, (cause, _)) = self.up.stack.last_mut().expect("update to run");
        let (cause, via) = (*cause, if matches!(top, Update::Shape { .. }) { Via::Shape } else { Via::Neighbor });
        let saved = self.enter((cause, via));
        let more = self.run_top();
        self.ctx = saved;
        more
    }

    fn run_top(&mut self) -> bool {
        let (top, _) = self.up.stack.last_mut().expect("update to run");
        match top {
            Update::Multi { source, block, skip, idx } => {
                let dir = UPDATE_ORDER[*idx];
                *idx += 1;
                if *idx < 6 && Some(UPDATE_ORDER[*idx]) == *skip {
                    *idx += 1;
                }
                let (more, source, block) = (*idx < 6, *source, *block);
                let at = source.offset(dir);
                let s = self.get(at);
                self.neighbor_changed_now(s, at, block, false);
                more
            }
            Update::Shape { dir, state, pos, from, flags, limit } => {
                let (dir, state, pos, from, fl, limit) = (*dir, *state, *pos, *from, *flags, *limit);
                self.shape_update_now(dir, pos, from, state, fl, limit);
                false
            }
            Update::Simple { pos, block } => {
                let (pos, block) = (*pos, *block);
                let s = self.get(pos);
                self.neighbor_changed_now(s, pos, block, false);
                false
            }
            Update::Full { state, pos, block, moved } => {
                let (state, pos, block, moved) = (*state, *pos, *block, *moved);
                self.neighbor_changed_now(state, pos, block, moved);
                false
            }
        }
    }

    /// `NeighborUpdater.executeShapeUpdate`.
    pub(crate) fn shape_update_now(&mut self, dir: Dir, pos: Pos, from: Pos, from_state: StateId, fl: u32, limit: i32) {
        let cur = self.get(pos);
        if fl & flag::SKIP_SHAPE_UPDATE_ON_WIRE == 0 || !self.is(cur, self.p.t.wire) {
            let new = self.update_shape(cur, pos, dir, from, from_state);
            self.update_or_destroy(cur, new, pos, fl, limit);
        }
    }

    /// `NeighborUpdater.executeUpdate`.
    pub(crate) fn neighbor_changed_now(&mut self, state: StateId, pos: Pos, block: u32, moved: bool) {
        self.handle_neighbor_changed(state, pos, block, moved);
    }

    /// `Level.scheduleTick`. The sub-tick counter advances even when the tick is a duplicate.
    pub(crate) fn schedule(&mut self, pos: Pos, block: u32, delay: i32, priority: i8) {
        let sub = self.next_sub();
        let trigger = (self.time as i64 + delay as i64).max(0) as u64;
        let cause = self.ctx;
        self.ticks.schedule(Tick { pos, block, trigger, priority, sub, cause });
    }

    /// `ServerLevel.blockEvent`: queued once per identical event.
    pub(crate) fn block_event(&mut self, pos: Pos, block: u32, a: i32, b: i32) {
        let ev = BlockEvent { pos, block, a, b };
        if self.event_set.insert(ev) {
            self.events.push_back((ev, self.ctx));
        }
    }

    /// Runs one game tick: the clock, scheduled ticks, block events, then block entities.
    pub fn tick(&mut self) {
        self.phase = Phase::Tick;
        self.tick_clocks();
        self.begin_level_tick();
        self.time += 1;
        self.ticks.collect(self.time);
        while let Some(t) = self.ticks.next_due() {
            self.phase = Phase::BlockTick;
            let s = self.get(t.pos);
            if self.block(s) == t.block {
                let id = self.queued_node(t.cause, Via::Scheduled, t.pos, What::Ticked { block: t.block });
                let saved = self.enter((id, Via::Direct));
                self.tick_block(s, t.pos);
                self.ctx = saved;
            }
        }
        self.ticks.finish();
        self.run_fluid_ticks();
        self.phase = Phase::RandomTick;
        self.random_ticks();
        self.phase = Phase::BlockEvent;
        while let Some((ev, cause)) = self.events.pop_front() {
            self.event_set.remove(&ev);
            let s = self.get(ev.pos);
            if self.block(s) == ev.block {
                let what = What::Event { block: ev.block, a: ev.a, b: ev.b };
                let id = self.queued_node(cause, Via::Queued, ev.pos, what);
                let saved = self.enter((id, Via::Direct));
                self.trigger_event(s, ev.pos, ev.a, ev.b);
                self.ctx = saved;
            }
        }
        self.phase = Phase::Entity;
        self.tick_entities();
        self.phase = Phase::BlockEntity;
        let n = self.bes.begin();
        for i in 0..n {
            if let Some(p) = self.bes.ticker(i) {
                let cause = self.bes.get(p).map_or((None, Via::Action), |b| b.cause);
                let id = self.queued_node(cause, Via::BlockEntity, p, What::EntityTicked);
                let saved = self.enter((id, Via::Direct));
                self.tick_block_entity(p);
                self.ctx = saved;
            }
        }
        self.bes.end();
        self.bound_light_log();
        self.ran += 1;
        self.phase = Phase::Action;
    }

    fn tick_block_entity(&mut self, pos: Pos) {
        if self.bes.moving(pos).is_some() {
            self.tick_moving(pos);
            return;
        }
        let s = self.get(pos);
        match self.p.kind(s) {
            Kind::Hopper => self.hopper_tick(pos),
            Kind::Crafter => self.crafter_tick(pos, s),
            Kind::DaylightDetector => self.daylight_tick_entity(pos, s),
            _ if self.p.info(s).is_a("BrewingStandBlock") => self.brewing_tick(pos, s),
            _ if self.p.info(s).is_a("AbstractFurnaceBlock") => self.furnace_tick(pos, s),
            _ if self.p.info(s).is_a("JukeboxBlock") => self.jukebox_tick(pos, s),
            _ if self.p.info(s).is_a("CreakingHeartBlock") => self.heart_be_tick(pos, s),
            _ if self.p.info(s).is_a("BeehiveBlock") => self.beehive_tick(pos, s),
            _ if self.p.info(s).is_a("SpawnerBlock") => self.spawner_tick(pos),
            _ if self.p.info(s).is_a("TrialSpawnerBlock") => self.trial_spawner_tick(pos, s),
            _ if self.p.info(s).is_a("EndGatewayBlock") => self.gateway_tick(pos),
            _ if self.p.info(s).is_a("CampfireBlock") => self.campfire_tick(pos, s),
            _ if self.p.info(s).is_a("VaultBlock") => self.vault_tick(pos, s),
            _ if self.p.info(s).is_a("PotentSulfurBlock") => self.sulfur_tick(pos, s),
            _ if self.p.info(s).is_a("SculkSensorBlock") || self.p.info(s).is_a("SculkShriekerBlock") => {
                self.vibration_tick(pos)
            }
            _ if self.p.info(s).is_a("SculkCatalystBlock") => self.catalyst_tick_entity(pos),
            _ => self.idle_ticker(pos, s),
        }
    }
}

/// Block classes whose block entity ticks the simulator copies, or whose ticking changes nothing
/// a machine can see (lids, sounds, beams, effects on players and mobs).
pub(crate) const BE_TICKS_COPIED: &[&str] = &[
    "JukeboxBlock",
    "CreakingHeartBlock",
    "HopperBlock",
    "CrafterBlock",
    "BrewingStandBlock",
    "AbstractFurnaceBlock",
    "MovingPistonBlock",
    "ShulkerBoxBlock",
    "ChestBlock",
    "SignBlock",
    "AbstractSkullBlock",
    "EnderChestBlock",
    "EnchantingTableBlock",
    "BellBlock",
    "BeaconBlock",
    "ConduitBlock",
    "DaylightDetectorBlock",
    "EndGatewayBlock",
    "CampfireBlock",
    "VaultBlock",
    "PotentSulfurBlock",
    "SculkSensorBlock",
    "SculkShriekerBlock",
    "SculkCatalystBlock",
    "BeehiveBlock",
    "SpawnerBlock",
    "TrialSpawnerBlock",
];

/// Slots of the containers comparators read, by block class.
pub(crate) fn container_size(info: &rdk_core::data::BlockInfo) -> Option<usize> {
    const SIZES: &[(&str, usize)] = &[
        ("ChestBlock", 27),
        ("BarrelBlock", 27),
        ("ShulkerBoxBlock", 27),
        ("HopperBlock", 5),
        ("CrafterBlock", 9),
        ("DispenserBlock", 9),
        ("AbstractFurnaceBlock", 3),
        ("BrewingStandBlock", 5),
    ];
    SIZES.iter().find(|(c, _)| info.is_a(c)).map(|&(_, n)| n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::LegacyRandom;

    fn sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        Sim::new(data.clone(), crate::Rules::detect(&data))
    }

    /// The level's generator after a block breaks with experience, against the draws the game's
    /// `spawnAfterBreak` takes: the amount, then one `nextInt(40)` for each orb. A player's
    /// explosion and a block broken with no tool are the ways the simulator reaches it.
    #[test]
    fn experience_draws_its_amount_then_one_number_for_each_orb() {
        let mut sim = sim();
        let pos = Pos::new(0, 1, 0);
        let orbs = |r: &mut LegacyRandom, mut n: i32| {
            while n > 0 {
                n -= experience_value(n);
                r.next_int(40);
            }
        };
        /// A block, whether it breaks with experience, and the amount the game draws.
        type Case = (&'static str, bool, fn(&mut LegacyRandom) -> i32);
        let cases: [Case; 7] = [
            ("lapis_ore", true, |r| r.next_int(4) + 2),
            ("redstone_ore", true, |r| r.next_int(5) + 1),
            ("sculk_sensor", true, |_| 5),
            ("gold_ore", true, |_| 0),
            ("spawner", true, |r| 15 + r.next_int(15) + r.next_int(15)),
            ("lapis_ore", false, |_| 0),
            ("infested_stone", true, |_| 0),
        ];
        for (seed, (id, xp, amount)) in cases.into_iter().enumerate() {
            let s = sim.p.data.block(&format!("minecraft:{id}")).unwrap().default_state;
            sim.random = LegacyRandom::new(seed as i64);
            let mut r = LegacyRandom::new(seed as i64);
            let n = amount(&mut r);
            orbs(&mut r, n);
            sim.spawn_after_break(s, pos, xp);
            assert_eq!(sim.random.next_long(), r.next_long(), "{id}");
        }
        let what: Vec<&str> = sim.notes.iter().map(|n| n.what.as_str()).collect();
        assert!(what.iter().any(|w| w.contains("silverfish")));
        assert!(what.iter().any(|w| w.contains("experience orbs")));
    }
}
