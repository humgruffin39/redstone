//! The world's core mechanics: setting blocks, neighbour and shape updates, ticks and events.
//! Mirrors `Level`, `ServerLevel`, `LevelChunk.setBlockState` and `CollectingNeighborUpdater`.

use crate::blocks::Kind;
use crate::causes::{From, UNKNOWN, Via, What};
use crate::meter::Work;
use crate::orientation::Orientation;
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
    Simple { pos: Pos, block: u32, orientation: Option<Orientation> },
    Full { state: StateId, pos: Pos, block: u32, orientation: Option<Orientation>, moved: bool },
    Multi { source: Pos, block: u32, orientation: Option<Orientation>, skip: Option<Dir>, idx: usize },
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
        if !self.in_bounds(pos) {
            return false;
        }
        if self.chunks.on {
            self.touch_chunk(pos);
        }
        let before = self.world.get(pos);
        if before == state {
            return false;
        }
        let id = self.change_node(pos, before, state);
        let saved = self.enter((id, Via::Direct));
        let done = self.set_block_in(pos, state, fl, limit, id);
        self.leave(saved);
        self.made(pos, id);
        done
    }

    fn set_block_in(&mut self, pos: Pos, state: StateId, fl: u32, limit: i32, id: Option<u32>) -> bool {
        let Some(old) = self.chunk_set(pos, state, fl) else { return false };
        let now = self.get(pos);
        if now == state {
            if fl & flag::CLIENTS != 0 {
                // `ServerLevel.sendBlockUpdated`.
                self.path_types.get_mut().invalidate(pos);
                self.count_send(pos);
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
            // `ServerLevel.onBlockStateChange` -> `updatePOIOnBlockStateChange`.
            self.update_poi_on_block_state_change(pos, old, now);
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
        self.count_change(pos, old, state, true);
        let new_block = self.block(state);
        let changed = self.block(old) != new_block;
        let moved = fl & flag::MOVE_BY_PISTON != 0;
        if changed && self.has_be(old) && !self.keeps_block_entity(state, old) {
            if fl & flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS == 0 {
                self.pre_remove_side_effects(pos, old);
            }
            self.bes.remove(pos);
            // `JukeboxBlockEntity.setRemoved`: a stop event, playing or not.
            if self.p.info(old).is_a("JukeboxBlock") {
                self.game_event_at(GameEvent::JukeboxStopPlay, pos, Context::of(None, Some(old)));
            }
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
        if self.has_be(state) && self.block(self.world.get(pos)) == new_block {
            if self.bes.get(pos).is_none() {
                self.new_block_entity(pos, state);
            } else if self.p.info(state).ticker {
                self.update_block_entity_ticker(pos, state);
            }
        }
        self.mark_unsaved(pos);
        Some(old)
    }

    /// `LevelChunk.updateBlockEntityTicker` as the state changes under a block entity: one that
    /// already ticks keeps its place, and one that starts again goes to the end of the line.
    fn update_block_entity_ticker(&mut self, pos: Pos, state: StateId) {
        if self.bes.moving(pos).is_some() {
            return;
        }
        // `isInLevel`: a chunk that is not in the level yet starts its own as it comes in.
        if self.has_ticker(state) && self.chunks.registered(pos) {
            self.flush_chunks();
            self.bes.start(pos);
        } else {
            self.bes.stop(pos);
        }
    }

    /// `EntityBlock.getTicker` on the server: whether a block entity ticks while its block is in
    /// this state. Only these four look past the block.
    pub(crate) fn has_ticker(&self, state: StateId) -> bool {
        let info = self.p.info(state);
        if !info.ticker {
            return false;
        }
        match self.p.kind(state) {
            Kind::Hopper | Kind::Crafter => true,
            Kind::DaylightDetector => self.dimension_type().has_skylight,
            _ if info.is_a("JukeboxBlock") => self.p.data.get(state, "has_record") == Some("true"),
            _ if info.is_a("CreakingHeartBlock") => self.heart_state(state) != "uprooted",
            _ if info.is_a("PotentSulfurBlock") => self.p.data.get(state, crate::nature::SULFUR_STATE) != Some("dry"),
            _ => true,
        }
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
        let ticks = self.has_ticker(state) && self.chunks.registered(pos);
        self.flush_chunks();
        self.bes.add(pos, data, None, ticks);
        let cause = self.cause();
        if let Some(be) = self.bes.get_mut(pos) {
            be.cause = cause;
        }
    }

    /// `BlockEntity.preRemoveSideEffects` and its overrides: a container's items spill out at the
    /// block's corner (`Containers.dropContents`, which draws for every slot, empty or not).
    fn pre_remove_side_effects(&mut self, pos: Pos, old: StateId) {
        let p = self.p.clone();
        let info = p.info(old);
        // `Containers.dropContents` asks for each slot, which draws a loot table not yet drawn;
        // a shulker box drops nothing here.
        if !info.is_a("ShulkerBoxBlock") {
            self.unpack_container_loot(pos, None);
        }
        let data = self.bes.get(pos).map(|b| b.data.clone());
        let corner = [pos.x as f64, pos.y as f64, pos.z as f64];
        let center = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        match data {
            Some(Data::Moving(_)) => self.final_tick(pos),
            // `ShulkerBoxBlockEntity.preRemoveSideEffects` does nothing: the items go with the box.
            Some(Data::Container(_)) if info.is_a("ShulkerBoxBlock") => {}
            Some(Data::Container(inv)) => {
                self.drop_stacks(corner, &inv.items);
                // `AbstractFurnaceBlockEntity.preRemoveSideEffects`.
                if info.is_a("AbstractFurnaceBlock") {
                    self.furnace_pop_experience(pos, center, &inv.cook.used);
                }
            }
            // `SculkShriekerBlockEntity.preRemoveSideEffects`.
            Some(Data::Listener(_)) if self.p.data.get(old, "shrieking") == Some("true") => {
                self.shrieker_try_respond(pos, old);
            }
            Some(Data::Other) => {
                if info.is_a("CampfireBlock") {
                    // `CampfireBlockEntity.preRemoveSideEffects`: its four slots.
                    let items = self.campfire_items(pos);
                    self.drop_stacks(corner, &items);
                } else if info.is_a("ChiseledBookShelfBlock") {
                    let items = self.be_slots(pos, 6);
                    self.drop_stacks(corner, &items);
                } else if info.is_a("ShelfBlock") {
                    let items = self.be_slots(pos, 3);
                    self.drop_stacks(corner, &items);
                } else if info.is_a("DecoratedPotBlock") {
                    let item = self.be_tag(pos, "item").and_then(|t| self.stack_from_nbt(&t));
                    self.drop_stacks(corner, &[item]);
                } else if info.is_a("JukeboxBlock") {
                    self.jukebox_pop_out(pos, old);
                } else if info.is_a("LecternBlock") && self.p.data.get(old, "has_book") == Some("true") {
                    // `LecternBlockEntity.preRemoveSideEffects`: the book a quarter block out front.
                    if let Some(book) = self.be_tag(pos, "Book").and_then(|t| self.stack_from_nbt(&t)) {
                        let step = Pos::new(0, 0, 0).offset(self.p.dir(old, crate::blocks::P::Facing));
                        let (xo, zo) = (0.25f32 * step.x as f32, 0.25f32 * step.z as f32);
                        let at = [pos.x as f64 + 0.5 + xo as f64, (pos.y + 1) as f64, pos.z as f64 + 0.5 + zo as f64];
                        self.spawn_item(at, book, 10);
                    }
                } else if info.is_a("CreakingHeartBlock") {
                    // `CreakingHeartBlockEntity.preRemoveSideEffects`.
                    self.heart_remove_protector(pos, None);
                }
            }
            _ => {}
        }
    }

    /// A block entity's `Items` list as `ContainerHelper.loadAllItems` reads it, `size` slots.
    pub(crate) fn be_slots(&self, pos: Pos, size: usize) -> Vec<Option<crate::world::Stack>> {
        let mut out = vec![None; size];
        if let Some(rdk_core::nbt::Nbt::List(items)) = self.be_tag(pos, "Items") {
            for it in &items {
                let rdk_core::nbt::Nbt::Compound(m) = it else { continue };
                let slot = match m.get("Slot") {
                    Some(rdk_core::nbt::Nbt::Byte(n)) => *n as usize,
                    Some(rdk_core::nbt::Nbt::Int(n)) => *n as usize,
                    _ => continue,
                };
                if slot < size {
                    out[slot] = self.stack_from_nbt(it);
                }
            }
        }
        out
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
    /// experience, whose amount is drawn from the level's generator, and silverfish.
    pub(crate) fn spawn_after_break(&mut self, s: StateId, pos: Pos, xp: bool) {
        self.spawn_after_break_with(s, pos, xp, None);
    }

    /// [`Sim::spawn_after_break`] with the tool it was broken with: its enchantments change
    /// the experience (`processBlockExperience`), and one in `prevents_infested_spawns` keeps
    /// the silverfish in.
    pub(crate) fn spawn_after_break_with(
        &mut self,
        s: StateId,
        pos: Pos,
        xp: bool,
        tool: Option<&crate::world::Stack>,
    ) {
        let tool = tool.filter(|t| t.count > 0).cloned();
        let p = self.p.clone();
        let info = p.info(s);
        let Some(class) = info.declarer("spawnAfterBreak") else { return };
        let range = match class {
            "InfestedBlock" => {
                // `spawnInfestation`, unless the tool has an enchantment in
                // `prevents_infested_spawns`.
                let kept = tool.as_ref().is_some_and(|t| self.ench_has_tag(t, "minecraft:prevents_infested_spawns"));
                if self.game_rule("block_drops") != Some("false") && !kept {
                    self.spawn_infestation(pos);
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
        // `tryDropExperience`: the amount, then the tool's `block_experience` effects.
        let n = match range {
            Some(Xp::Constant(n)) => n,
            // RANDOM: `UniformInt.sample`, `Mth.randomBetweenInclusive`.
            Some(Xp::Uniform(lo, hi)) => self.random.next_int_between(lo, hi),
            None => {
                self.note(pos, "the block drops experience by a kind of range the simulator does not copy");
                return;
            }
        };
        let n = match &tool {
            Some(t) => {
                let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
                self.ench_block_experience(t, n, c)
            }
            None => n,
        };
        if n > 0 {
            self.pop_experience(pos, n);
        }
    }

    /// `Block.popExperience`: orbs from the middle of the block.
    pub(crate) fn pop_experience(&mut self, pos: Pos, n: i32) {
        if self.game_rule("block_drops") != Some("false") {
            let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
            self.award_experience(at, n);
        }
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
        self.speaking(pos, |s| s.tell_comparators(pos, block));
    }

    fn tell_comparators(&mut self, pos: Pos, block: u32) {
        for d in Dir::HORIZONTAL {
            let mut at = pos.offset(d);
            if !self.has_chunk_at(at) {
                continue;
            }
            let mut s = self.get(at);
            if self.is(s, self.p.t.comparator) {
                self.neighbor_changed_full(s, at, block, None, false);
            } else if self.conductor_at(at) {
                at = at.offset(d);
                s = self.get(at);
                if self.is(s, self.p.t.comparator) {
                    self.neighbor_changed_full(s, at, block, None, false);
                }
            }
        }
    }

    /// `ServerLevel.updateNeighborsAt(pos, block)`, which draws an orientation of its own.
    pub(crate) fn update_neighbors_at(&mut self, pos: Pos, block: u32) {
        let orientation = self.initial_orientation(None, None);
        self.update_neighbors_toward(pos, block, orientation);
    }

    /// `Level.updateNeighborsAt(pos, block, orientation)`.
    pub(crate) fn update_neighbors_toward(&mut self, pos: Pos, block: u32, orientation: Option<Orientation>) {
        self.add_and_run(Update::Multi { source: pos, block, orientation, skip: None, idx: 0 });
    }

    /// `Level.updateNeighborsAtExceptFromFacing`.
    pub(crate) fn update_neighbors_except(
        &mut self,
        pos: Pos,
        block: u32,
        skip: Dir,
        orientation: Option<Orientation>,
    ) {
        let idx = if UPDATE_ORDER[0] == skip { 1 } else { 0 };
        self.add_and_run(Update::Multi { source: pos, block, orientation, skip: Some(skip), idx });
    }

    pub(crate) fn neighbor_changed(&mut self, pos: Pos, block: u32, orientation: Option<Orientation>) {
        self.add_and_run(Update::Simple { pos, block, orientation });
    }

    pub(crate) fn neighbor_changed_full(
        &mut self,
        state: StateId,
        pos: Pos,
        block: u32,
        orientation: Option<Orientation>,
        moved: bool,
    ) {
        self.add_and_run(Update::Full { state, pos, block, orientation, moved });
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
        let from = match u {
            Update::Multi { source, .. } => From::Around(source),
            Update::Shape { from, .. } => From::At(from),
            Update::Simple { pos, .. } | Update::Full { pos, .. } => From::To(pos),
        };
        self.up.count += 1;
        if !too_many {
            let cause = if self.tracing { self.sender(from) } else { self.ctx };
            let entry = (u, cause);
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
        self.leave(saved);
        more
    }

    fn run_top(&mut self) -> bool {
        let (top, _) = self.up.stack.last_mut().expect("update to run");
        match top {
            Update::Multi { source, block, orientation, skip, idx } => {
                let dir = UPDATE_ORDER[*idx];
                *idx += 1;
                if *idx < 6 && Some(UPDATE_ORDER[*idx]) == *skip {
                    *idx += 1;
                }
                let (more, source, block, mut o, skip) = (*idx < 6, *source, *block, *orientation, *skip);
                let at = source.offset(dir);
                let s = self.get(at);
                if self.rules.redstone_experiments {
                    if o.is_none() {
                        // `MultiNeighborUpdate.runNext` draws one for all it has left to tell.
                        o = self.initial_orientation(skip.map(Dir::opposite), None);
                        if let Some((Update::Multi { orientation, .. }, _)) = self.up.stack.last_mut() {
                            *orientation = o;
                        }
                    }
                    o = o.map(|o| o.with_front(dir));
                }
                self.neighbor_changed_now(s, at, block, o, false);
                more
            }
            Update::Shape { dir, state, pos, from, flags, limit } => {
                let (dir, state, pos, from, fl, limit) = (*dir, *state, *pos, *from, *flags, *limit);
                self.shape_update_now(dir, pos, from, state, fl, limit);
                false
            }
            Update::Simple { pos, block, orientation } => {
                let (pos, block, orientation) = (*pos, *block, *orientation);
                let s = self.get(pos);
                self.neighbor_changed_now(s, pos, block, orientation, false);
                false
            }
            Update::Full { state, pos, block, orientation, moved } => {
                let (state, pos, block, orientation, moved) = (*state, *pos, *block, *orientation, *moved);
                self.neighbor_changed_now(state, pos, block, orientation, moved);
                false
            }
        }
    }

    /// `NeighborUpdater.executeShapeUpdate`.
    pub(crate) fn shape_update_now(&mut self, dir: Dir, pos: Pos, from: Pos, from_state: StateId, fl: u32, limit: i32) {
        let cur = self.get(pos);
        self.count_block(Work::ShapeUpdate, pos, cur);
        if fl & flag::SKIP_SHAPE_UPDATE_ON_WIRE == 0 || !self.is(cur, self.p.t.wire) {
            let new = self.update_shape(cur, pos, dir, from, from_state);
            self.update_or_destroy(cur, new, pos, fl, limit);
        }
    }

    /// `NeighborUpdater.executeUpdate`.
    pub(crate) fn neighbor_changed_now(
        &mut self,
        state: StateId,
        pos: Pos,
        block: u32,
        orientation: Option<Orientation>,
        moved: bool,
    ) {
        #[cfg(test)]
        self.up.heard.push((pos, block, orientation));
        self.count_block(Work::NeighborUpdate, pos, state);
        let before = self.count_hearer(pos, state);
        self.handle_neighbor_changed(state, pos, block, orientation, moved);
        self.count_heard(before);
    }

    /// `Level.scheduleTick`. The sub-tick counter advances even when the tick is a duplicate.
    pub(crate) fn schedule(&mut self, pos: Pos, block: u32, delay: i32, priority: i8) {
        let sub = self.next_sub();
        let trigger = (self.time as i64 + delay as i64).max(0) as u64;
        let cause = self.cause();
        // A chunk whose ticks are not in the level takes none.
        if !self.chunks.registered(pos) {
            return;
        }
        self.ticks.schedule(Tick { pos, block, trigger, priority, sub, cause });
    }

    /// `ServerLevel.blockEvent`: queued once per identical event.
    pub(crate) fn block_event(&mut self, pos: Pos, block: u32, a: i32, b: i32) {
        let ev = BlockEvent { pos, block, a, b };
        if self.event_set.insert(ev) {
            let cause = self.cause();
            self.events.push_back((ev, cause));
        }
    }

    /// Runs one game tick (`MinecraftServer.tickChildren`): the functions, the clocks, each level
    /// of the server, then the players.
    pub fn tick(&mut self) {
        self.end_action();
        self.idle(Via::Game);
        self.phase = Phase::Tick;
        self.each_level(|s| {
            s.settle_chunks();
            s.end_client_ticks();
        });
        self.tick_functions();
        self.tick_clocks();
        self.each_level(Sim::tick_level);
        self.phase = Phase::Entity;
        self.tick_players();
        self.each_level(|s| {
            if s.has_other_levels() {
                s.entities.retain(|e| !e.stand_in);
            }
            s.end_chunk_tick();
            s.settle_chunks();
            s.bound_light_log();
        });
        self.ran += 1;
        self.each_level(Sim::count_tick_done);
        self.phase = Phase::Action;
        self.idle(Via::Action);
    }

    /// `ServerLevel.tick`: the border, the weather, scheduled ticks, block events, entities, then
    /// block entities. Only the overworld of several levels advances the game time and runs
    /// scheduled functions (`tickTime`).
    fn tick_level(&mut self) {
        self.phase = Phase::Tick;
        self.begin_level_tick();
        if !self.has_other_levels() || self.dimension() == crate::Dimension::Overworld {
            self.time += 1;
            self.run_scheduled_functions(self.time as i64);
        }
        self.ticks.collect(self.time, |c| self.chunks.runs_scheduled_ticks(c));
        while let Some(t) = self.ticks.next_due() {
            self.phase = Phase::BlockTick;
            let s = self.get(t.pos);
            if self.block(s) == t.block {
                let id = self.queued_node(t.cause, Via::Scheduled, t.pos, What::Ticked { block: t.block });
                let saved = self.enter((id, Via::Direct));
                self.count_ticker(Work::BlockTick, t.pos, s);
                self.tick_block(s, t.pos);
                self.leave(saved);
            }
        }
        self.ticks.finish();
        self.run_fluid_ticks();
        self.as_work("raids", Sim::raids_tick);
        self.phase = Phase::RandomTick;
        self.tick_tickets();
        self.random_ticks();
        self.unload_chunks();
        self.track_framed_maps();
        self.count_sending();
        self.phase = Phase::BlockEvent;
        let mut later = Vec::new();
        while let Some((ev, cause)) = self.events.pop_front() {
            self.event_set.remove(&ev);
            if !self.chunks.runs_block_events(ev.pos) {
                later.push((ev, cause));
                continue;
            }
            let s = self.get(ev.pos);
            if self.block(s) == ev.block {
                let what = What::Event { block: ev.block, a: ev.a, b: ev.b };
                let id = self.queued_node(cause, Via::Queued, ev.pos, what);
                let saved = self.enter((id, Via::Direct));
                self.count_ticker(Work::BlockEvent, ev.pos, s);
                if self.trigger_event(s, ev.pos, ev.a, ev.b) {
                    self.count_block(Work::EventPacket, ev.pos, s);
                }
                self.leave(saved);
            }
        }
        for (ev, cause) in later {
            if self.event_set.insert(ev) {
                self.events.push_back((ev, cause));
            }
        }
        self.phase = Phase::Entity;
        self.count_empty_time();
        if self.chunks.active() {
            self.as_work("the dragon fight", Sim::dragon_fight_tick);
            self.tick_entities();
            self.phase = Phase::BlockEntity;
            self.tick_block_entities();
        }
        self.count_nobody();
        self.phase = Phase::Entity;
        self.tick_entity_manager(false);
    }

    /// `Level.tickBlockEntities`.
    fn tick_block_entities(&mut self) {
        self.flush_chunks();
        let n = self.bes.begin();
        for i in 0..n {
            // `LevelChunk.isTicking`: none beyond the world border.
            if let Some(p) = self.bes.ticker(i)
                && self.border.contains_block(p)
                && self.chunks.runs_block_entities(p)
            {
                let cause = self.bes.get(p).map_or(UNKNOWN, |b| b.cause);
                self.as_step(cause, Via::BlockEntity, p, What::BlockEntityTicked, |s| s.tick_block_entity(p));
            }
        }
        self.bes.end();
    }

    fn tick_block_entity(&mut self, pos: Pos) {
        self.count_ticker_at(Work::BlockEntityTick, pos);
        if self.bes.moving(pos).is_some() {
            self.tick_moving(pos);
            return;
        }
        // `BoundTickingBlockEntity.tick` reads the block from its chunk, which takes no ticket.
        let s = self.peek(pos);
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
            _ if self.p.info(s).is_a("BellBlock") => self.bell_tick(pos),
            _ if self.p.info(s).is_a("BeaconBlock") => self.beacon_tick(pos),
            _ if self.p.info(s).is_a("ConduitBlock") => self.conduit_tick(pos),
            _ if self.p.info(s).is_a("SignBlock") => self.sign_tick(pos),
            _ if self.p.info(s).is_a("CampfireBlock") => self.campfire_tick(pos, s),
            _ if self.p.info(s).is_a("VaultBlock") => self.vault_tick(pos, s),
            _ if self.p.info(s).is_a("PotentSulfurBlock") => self.sulfur_tick(pos, s),
            _ if self.p.info(s).is_a("SculkSensorBlock") || self.p.info(s).is_a("SculkShriekerBlock") => {
                self.vibration_tick(pos)
            }
            _ if self.p.info(s).is_a("SculkCatalystBlock") => self.spreader_update_cursors(pos),
            _ if self.p.info(s).is_a("ShulkerBoxBlock") => self.shulker_box_tick(pos, s),
            _ => self.idle_ticker(pos, s),
        }
    }
}

/// Block classes whose block entity ticks the simulator copies, or whose ticking changes nothing
/// a machine can see (lids, sounds, beams).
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
    /// `spawnAfterBreak` takes: the amount, then one `nextInt(40)` for each orb (`tryMergeToExisting`;
    /// the orbs draw from their own generators). A player's explosion and a block broken with no
    /// tool are the ways the simulator reaches it.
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
        // `spawnInfestation` lets out a silverfish.
        let silverfish =
            |e: &crate::Entity| matches!(&e.kind, crate::EntityKind::Living(l) if l.id == "minecraft:silverfish");
        assert!(sim.entities.iter().any(silverfish));
        assert!(sim.entities.iter().any(|e| matches!(e.kind, crate::EntityKind::ExperienceOrb { .. })));
    }

    /// A chest that goes spills every slot as `Containers.dropContents` does: three doubles for
    /// each slot from the level's generator, empty or not, then for a stack a split size and three
    /// triangle draws per item entity.
    #[test]
    fn a_removed_chest_spills_its_slots() {
        let mut sim = sim();
        let pos = Pos::new(2, 1, 3);
        let chest = sim.p.data.block("minecraft:chest").unwrap().default_state;
        sim.put(pos, chest);
        let max = 64;
        let st = |item: &str, count| world::Stack { item: item.into(), count, max, components: None };
        if let Some(Data::Container(inv)) = sim.bes.map.get_mut(&pos).map(|b| &mut b.data) {
            inv.items[0] = Some(st("minecraft:stone", 40));
            inv.items[26] = Some(st("minecraft:dirt", 1));
        }
        sim.random = LegacyRandom::new(7);
        let mut r = LegacyRandom::new(7);
        let mut want = Vec::new();
        for slot in 0..27 {
            let x = pos.x as f64 + r.next_double() * 0.75 + 0.125;
            let y = pos.y as f64 + r.next_double() * 0.75;
            let z = pos.z as f64 + r.next_double() * 0.75 + 0.125;
            let mut left = match slot {
                0 => 40,
                26 => 1,
                _ => 0,
            };
            while left > 0 {
                let n = (r.next_int(21) + 10).min(left);
                left -= n;
                let v = [
                    r.triangle(0.0, 0.11485000171139836),
                    r.triangle(0.2, 0.11485000171139836),
                    r.triangle(0.0, 0.11485000171139836),
                ];
                want.push(([x, y, z], n as u32, v));
            }
        }
        sim.set_block(pos, 0, flag::ALL);
        let got: Vec<_> = sim
            .entities
            .iter()
            .filter_map(|e| match &e.kind {
                crate::EntityKind::Item { stack, .. } => Some((e.pos, stack.count, e.vel)),
                _ => None,
            })
            .collect();
        assert_eq!(got, want);
        assert_eq!(sim.random.next_long(), r.next_long());
    }

    /// A furnace that goes gives the experience of what it cooked: `createExperience` rounds
    /// down and draws a float for the fraction, after the three slots' spill draws.
    #[test]
    fn a_removed_furnace_gives_its_experience() {
        let mut sim = sim();
        let pos = Pos::new(0, 1, 0);
        let furnace = sim.p.data.block("minecraft:furnace").unwrap().default_state;
        let recipe = sim
            .p
            .data
            .cooking
            .iter()
            .find(|c| c.kind == "smelting" && c.result.0 == "minecraft:iron_ingot")
            .unwrap()
            .clone();
        for (seed, times) in [(1i64, 3), (2, 3), (3, 10)] {
            sim.put(pos, furnace);
            if let Some(Data::Container(inv)) = sim.bes.map.get_mut(&pos).map(|b| &mut b.data) {
                inv.cook.used = vec![(recipe.id.clone(), times)];
            }
            sim.entities.clear();
            sim.random = LegacyRandom::new(seed);
            let mut r = LegacyRandom::new(seed);
            for _ in 0..9 {
                r.next_double();
            }
            let total = times as f32 * recipe.experience;
            let mut xp = total.floor() as i32;
            let fraction = total - total.floor();
            if fraction != 0.0 && r.next_float() < fraction {
                xp += 1;
            }
            sim.set_block(pos, 0, flag::ALL);
            let got: i32 = sim
                .entities
                .iter()
                .map(|e| match e.kind {
                    crate::EntityKind::ExperienceOrb { value, count, .. } => value * count,
                    _ => 0,
                })
                .sum();
            assert_eq!(got, xp, "{times} times {}", recipe.experience);
        }
    }
}
