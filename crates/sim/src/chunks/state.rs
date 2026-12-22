//! What the tickets come to: `DistanceManager`, the holders of `ChunkMap`, and the visibility
//! and loading states `PersistentEntitySectionManager` keeps for each chunk.
//!
//! The game loads and promotes chunks on other threads. Here a load that is waited for is done at
//! once, and everything else is done between two ticks ([`State::settle`]): before the next one,
//! or as many ticks later as `ChunkRules::load_delay` says.
//!
//! A chunk is saved only while it is marked as changed. Besides when it is unloaded, that is at
//! most every ten seconds for each chunk ([`State::eager_saves`]), and when the server saves all
//! of them ([`State::autosave`]).

use super::graph::{Graph, Levels};
use super::table::{Chunk, Table};
use super::ticket::{ENTITY_TICKING, FULL, MAX_LEVEL, Moved, TicketStorage, TicketType};
use super::{ChunkRules, FullStatus};
use crate::world::FxMap;
use std::collections::BTreeSet;

/// `SimulationChunkTracker.MAX_LEVEL`: past every chunk that runs.
const SIMULATION_MAX: i32 = 33;

/// How far `naturalSpawnChunkCounter` counts.
const SPAWN_DISTANCE: i32 = 8;

/// How far `playerTicketManager` counts.
const VIEW_DISTANCE: i32 = 32;

/// `EAGER_CHUNK_SAVE_COOLDOWN_IN_MILLIS`, at 20 ticks a second.
const SAVE_COOLDOWN: u64 = 200;

/// `CHUNK_SAVED_EAGERLY_PER_TICK`.
const SAVES_PER_TICK: usize = 20;

/// `MinecraftServer.computeNextAutosaveInterval` at 20 ticks a second.
pub(super) const AUTOSAVE_INTERVAL: u32 = 6000;

/// `Visibility`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Visibility {
    Hidden,
    Tracked,
    Ticking,
}

impl Visibility {
    /// `fromFullChunkStatus`.
    fn of(status: FullStatus) -> Visibility {
        match status {
            FullStatus::Inaccessible => Visibility::Hidden,
            FullStatus::Full | FullStatus::BlockTicking => Visibility::Tracked,
            FullStatus::EntityTicking => Visibility::Ticking,
        }
    }
}

/// `PersistentEntitySectionManager.ChunkLoadStatus`; a chunk that is not listed is `FRESH`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntityLoad {
    Pending,
    Loaded,
}

/// What the level must do about a chunk that changed.
#[derive(Clone, Copy, Debug)]
pub(super) enum Event {
    /// `ChunkStatusTasks.full`: its block entities start.
    Registered(Chunk),
    /// `ServerLevel.startTickingChunk`: its saved ticks are counted from now.
    Unpacked(Chunk),
}

/// `ChunkHolder`.
#[derive(Clone, Copy, Debug)]
struct Holder {
    /// `ticketLevel` and `oldTicketLevel`.
    level: i32,
    old: i32,
    /// Waiting in `chunksToUpdateFutures`.
    queued: bool,
    /// Whether the chunk is loaded and may be read (`getFullChunkFuture`).
    full: bool,
    /// Whether `getTickingChunkFuture` is done.
    ticking: bool,
    /// Whether its block entities and scheduled ticks are in the level, as they stay until it
    /// is unloaded.
    registered: bool,
    /// Listed in `State::promoting`: `isReadyForSaving` is false meanwhile.
    promoting: bool,
    /// The tick a chunk that is not in memory has been read by.
    due: u64,
    /// `ChunkAccess.isUnsaved`.
    unsaved: bool,
    /// `wasAccessibleSinceLastSave`.
    accessible: bool,
    /// `nextChunkSaveTime`, in ticks.
    next_save: u64,
}

impl Holder {
    fn new(level: i32) -> Holder {
        Holder {
            level,
            old: MAX_LEVEL + 1,
            queued: false,
            full: false,
            ticking: false,
            registered: false,
            promoting: false,
            due: 0,
            unsaved: false,
            accessible: false,
            next_save: 0,
        }
    }

    /// `ChunkHolder.isReadyForSaving`, with the chunk there.
    fn ready(&self) -> bool {
        self.registered && (self.level >= FULL || !self.promoting)
    }

    /// `ChunkMap.saveChunkIfNeeded`: whether the chunk is to be saved now, which it then counts as.
    fn save(&mut self, now: u64) -> bool {
        if !self.accessible || !self.ready() || !self.unsaved || now < self.next_save {
            return false;
        }
        self.unsaved = false;
        self.accessible = status_of(self.level) >= FullStatus::Full;
        self.next_save = now + SAVE_COOLDOWN;
        true
    }
}

#[derive(Clone)]
pub(super) struct State {
    /// Whether levels follow the tickets.
    on: bool,
    pub(super) tickets: TicketStorage,
    loading: Graph,
    holders: FxMap<Chunk, Holder>,
    simulation: Graph,
    simulated: Table<i32>,
    spawning: Near,
    viewing: Near,
    /// `playersPerChunk`, by how many.
    players: FxMap<Chunk, usize>,
    view_distance: i32,
    simulation_distance: i32,
    /// `playerTicketManager.queueLevels`.
    queue_levels: FxMap<Chunk, i32>,
    /// The player tickets to add or remove once the tick is over.
    requests: Vec<(i32, Chunk, bool)>,
    /// `chunksToUpdateFutures`.
    updated: Vec<Chunk>,
    /// Chunks whose level rose past a status they have not reached.
    promoting: Vec<Chunk>,
    /// `toDrop`.
    to_drop: BTreeSet<Chunk>,
    pub(super) events: Vec<Event>,
    /// `chunkVisibility`, with when each chunk got it.
    visible: FxMap<Chunk, (Visibility, u64)>,
    changes: u64,
    /// `chunkLoadStatuses`.
    pub(super) entity_loads: FxMap<Chunk, EntityLoad>,
    /// `loadingInbox`, each chunk with the tick its entities have been read by.
    inbox: Vec<(Chunk, u64)>,
    /// `chunksToUnload`.
    pub(super) to_unload: BTreeSet<Chunk>,
    /// `chunksToEagerlySave`.
    eager: Vec<Chunk>,
    /// Ticks since the server started.
    now: u64,
    /// `ChunkRules::load_delay`.
    delay: u64,
    /// `MinecraftServer.ticksUntilAutosave`.
    autosave_in: u32,
}

/// A `FixedPlayerDistanceChunkTracker`: how far each chunk is from a player, up to `most`.
#[derive(Clone)]
struct Near {
    graph: Graph,
    levels: Table<i32>,
    most: i32,
}

struct NearLevels<'a> {
    levels: &'a mut Table<i32>,
    most: i32,
    players: &'a FxMap<Chunk, usize>,
    changed: &'a mut Vec<Chunk>,
}

impl Levels for NearLevels<'_> {
    fn level(&self, c: Chunk) -> i32 {
        self.levels.get(c).copied().unwrap_or(self.most + 2)
    }

    fn set_level(&mut self, c: Chunk, level: i32) {
        if level > self.most {
            self.levels.remove(c);
        } else {
            self.levels.insert(c, level);
        }
        self.changed.push(c);
    }

    fn source(&self, c: Chunk) -> i32 {
        if self.players.contains_key(&c) { 0 } else { i32::MAX }
    }
}

impl Near {
    fn new(most: i32) -> Near {
        Near { graph: Graph::new(most + 2), levels: Table::new(16), most }
    }

    fn update(&mut self, c: Chunk, players: &FxMap<Chunk, usize>) {
        let here = players.contains_key(&c);
        let at = NearLevels { levels: &mut self.levels, most: self.most, players, changed: &mut Vec::new() };
        self.graph.update(c, if here { 0 } else { i32::MAX }, here, &at);
    }

    fn run(&mut self, players: &FxMap<Chunk, usize>) -> Vec<Chunk> {
        let mut changed = Vec::new();
        self.graph.run(&mut NearLevels { levels: &mut self.levels, most: self.most, players, changed: &mut changed });
        changed
    }
}

struct Simulated<'a> {
    levels: &'a mut Table<i32>,
    tickets: &'a TicketStorage,
}

impl Levels for Simulated<'_> {
    fn level(&self, c: Chunk) -> i32 {
        self.levels.get(c).copied().unwrap_or(SIMULATION_MAX)
    }

    fn set_level(&mut self, c: Chunk, level: i32) {
        if level >= SIMULATION_MAX {
            self.levels.remove(c);
        } else {
            self.levels.insert(c, level);
        }
    }

    fn source(&self, c: Chunk) -> i32 {
        self.tickets.level_at(c, true)
    }
}

struct Loading<'a> {
    holders: &'a mut FxMap<Chunk, Holder>,
    tickets: &'a TicketStorage,
    updated: &'a mut Vec<Chunk>,
    to_drop: &'a mut BTreeSet<Chunk>,
}

impl Levels for Loading<'_> {
    fn level(&self, c: Chunk) -> i32 {
        self.holders.get(&c).map_or(MAX_LEVEL + 1, |h| h.level)
    }

    /// `LoadingChunkTracker.setLevel` with `ChunkMap.updateChunkScheduling`.
    fn set_level(&mut self, c: Chunk, level: i32) {
        if self.level(c) == level {
            return;
        }
        let h = self.holders.entry(c).or_insert_with(|| Holder::new(level));
        h.level = level;
        if level > MAX_LEVEL {
            self.to_drop.insert(c);
        } else {
            self.to_drop.remove(&c);
        }
        if !std::mem::replace(&mut h.queued, true) {
            self.updated.push(c);
        }
    }

    fn source(&self, c: Chunk) -> i32 {
        self.tickets.level_at(c, false)
    }
}

/// `ChunkLevel.fullStatus`.
fn status_of(level: i32) -> FullStatus {
    match level {
        ..=31 => FullStatus::EntityTicking,
        32 => FullStatus::BlockTicking,
        33 => FullStatus::Full,
        _ => FullStatus::Inaccessible,
    }
}

impl State {
    pub(super) fn new(rules: &ChunkRules, on: bool) -> State {
        State {
            on,
            tickets: TicketStorage::default(),
            loading: Graph::new(MAX_LEVEL + 2),
            holders: FxMap::default(),
            simulation: Graph::new(SIMULATION_MAX + 1),
            simulated: Table::new(16),
            spawning: Near::new(SPAWN_DISTANCE),
            viewing: Near::new(VIEW_DISTANCE),
            players: FxMap::default(),
            // `ChunkMap.setServerViewDistance`.
            view_distance: rules.view_distance.clamp(2, 32),
            simulation_distance: rules.simulation_distance,
            queue_levels: FxMap::default(),
            requests: Vec::new(),
            updated: Vec::new(),
            promoting: Vec::new(),
            to_drop: BTreeSet::new(),
            events: Vec::new(),
            visible: FxMap::default(),
            changes: 0,
            entity_loads: FxMap::default(),
            inbox: Vec::new(),
            to_unload: BTreeSet::new(),
            eager: Vec::new(),
            now: 0,
            delay: rules.load_delay as u64,
            autosave_in: rules.autosave_in,
        }
    }

    /// The chunks of a server started again, with the tickets that are saved.
    pub(super) fn reopen(&mut self, on: bool) {
        let rules = ChunkRules {
            view_distance: self.view_distance,
            simulation_distance: self.simulation_distance,
            load_delay: self.delay as u32,
            ..ChunkRules::default()
        };
        let saved = self.tickets.saved();
        *self = State::new(&rules, on);
        for (c, t) in saved {
            self.add_ticket(c, t.kind, t.level);
            self.tickets.set_left(c, t);
        }
    }

    fn tell(&mut self, moved: Vec<Moved>) {
        if !self.on {
            return;
        }
        for m in &moved {
            if m.simulation {
                let at = Simulated { levels: &mut self.simulated, tickets: &self.tickets };
                self.simulation.moved(m, &at);
            } else {
                let at = Loading {
                    holders: &mut self.holders,
                    tickets: &self.tickets,
                    updated: &mut self.updated,
                    to_drop: &mut self.to_drop,
                };
                self.loading.moved(m, &at);
            }
        }
    }

    pub(super) fn add_ticket(&mut self, c: Chunk, kind: TicketType, level: i32) -> bool {
        let mut moved = Vec::new();
        let added = self.tickets.add(c, kind, level, &mut moved);
        self.tell(moved);
        added
    }

    pub(super) fn remove_ticket(&mut self, c: Chunk, kind: TicketType, level: i32) -> bool {
        let mut moved = Vec::new();
        let removed = self.tickets.remove(c, kind, level, &mut moved);
        self.tell(moved);
        removed
    }

    /// `TicketStorage.purgeStaleTickets`.
    pub(super) fn purge(&mut self) {
        let mut moved = Vec::new();
        let holders = &self.holders;
        let ready = |c| holders.get(&c).is_none_or(|h| !h.promoting || h.ready());
        self.tickets.purge(ready, &mut moved);
        self.tell(moved);
    }

    /// `DistanceManager.getPlayerTicketLevel`.
    fn player_level(&self) -> i32 {
        (ENTITY_TICKING - self.simulation_distance).max(0)
    }

    /// `DistanceManager.addPlayer`.
    pub(super) fn add_player(&mut self, c: Chunk) {
        *self.players.entry(c).or_insert(0) += 1;
        self.spawning.update(c, &self.players);
        self.viewing.update(c, &self.players);
        self.add_ticket(c, TicketType::PlayerSimulation, self.player_level());
    }

    /// `DistanceManager.removePlayer`.
    pub(super) fn remove_player(&mut self, c: Chunk) {
        let Some(n) = self.players.get_mut(&c) else { return };
        *n -= 1;
        if *n == 0 {
            self.players.remove(&c);
            self.spawning.update(c, &self.players);
            self.viewing.update(c, &self.players);
            self.remove_ticket(c, TicketType::PlayerSimulation, self.player_level());
        }
    }

    /// `ServerChunkCache.runDistanceManagerUpdates`: the levels follow the tickets, and what a
    /// chunk is no longer near enough for stops at once.
    pub(super) fn run_updates(&mut self) -> bool {
        self.spawning.run(&self.players);
        self.simulation.run(&mut Simulated { levels: &mut self.simulated, tickets: &self.tickets });
        for c in self.viewing.run(&self.players) {
            let far = VIEW_DISTANCE + 2;
            let level = self.viewing.levels.get(c).copied().unwrap_or(far);
            let old = if level >= far {
                self.queue_levels.remove(&c)
            } else {
                self.queue_levels.insert(c, level)
            };
            let sees = level <= self.view_distance;
            if (old.unwrap_or(far) <= self.view_distance) != sees {
                self.requests.push((level, c, sees));
            }
        }
        let mut any = self.loading.run(&mut Loading {
            holders: &mut self.holders,
            tickets: &self.tickets,
            updated: &mut self.updated,
            to_drop: &mut self.to_drop,
        });
        for c in std::mem::take(&mut self.updated) {
            any = true;
            self.update_futures(c);
        }
        any
    }

    /// `ChunkHolder.updateFutures`.
    fn update_futures(&mut self, c: Chunk) {
        let Some(h) = self.holders.get_mut(&c) else { return };
        h.queued = false;
        let (old, new) = (status_of(h.old), status_of(h.level));
        h.old = h.level;
        h.full &= new >= FullStatus::Full;
        h.ticking &= new >= FullStatus::BlockTicking;
        h.accessible |= new >= FullStatus::Full;
        if old < FullStatus::Full && new >= FullStatus::Full {
            h.due = if h.registered { self.now } else { self.now + self.delay };
        }
        if new > old {
            if !std::mem::replace(&mut h.promoting, true) {
                self.promoting.push(c);
            }
        } else if new < old {
            self.set_visibility(c, Visibility::of(new));
        }
    }

    /// `PersistentEntitySectionManager.updateChunkStatus`.
    fn set_visibility(&mut self, c: Chunk, to: Visibility) {
        self.changes += 1;
        if to == Visibility::Hidden {
            self.visible.remove(&c);
            self.to_unload.insert(c);
        } else {
            self.visible.insert(c, (to, self.changes));
            self.to_unload.remove(&c);
            self.request_entities(c);
        }
    }

    /// `ensureChunkQueuedForLoad`: the entities arrive at the next `tick`.
    pub(super) fn request_entities(&mut self, c: Chunk) {
        if let std::collections::hash_map::Entry::Vacant(e) = self.entity_loads.entry(c) {
            e.insert(EntityLoad::Pending);
            self.inbox.push((c, self.now + self.delay));
        }
    }

    /// `processPendingLoads`: the chunks whose entities have been read, or all of them if `hurry`.
    pub(super) fn arrived(&mut self, hurry: bool) -> Vec<Chunk> {
        let (now, late) = std::mem::take(&mut self.inbox).into_iter().partition(|(_, due)| hurry || *due <= self.now);
        self.inbox = late;
        let now: Vec<(Chunk, u64)> = now;
        now.into_iter().map(|(c, _)| c).collect()
    }

    /// `ChunkStatusTasks.full`. Reading a chunk marks it, so it is saved again soon.
    fn make_full(&mut self, c: Chunk) {
        let Some(h) = self.holders.get_mut(&c).filter(|h| h.level <= FULL) else { return };
        h.full = true;
        if !std::mem::replace(&mut h.registered, true) {
            h.unsaved = true;
            self.events.push(Event::Registered(c));
            self.save_eagerly(c);
        }
    }

    /// `prepareTickingChunk` and `prepareEntityTickingChunk`: chunk `c` gets as far as its level
    /// and the chunks around it let it. Whether it is as far as its level says.
    fn promote(&mut self, c: Chunk) -> bool {
        let Some(h) = self.holders.get(&c) else { return true };
        let want = status_of(h.level);
        if want < FullStatus::Full {
            return true;
        }
        let around = |r: i32| {
            let there = |x, z| self.holders.get(&(x, z)).is_some_and(|h| h.full);
            (c.0 - r..=c.0 + r).all(|x| (c.1 - r..=c.1 + r).all(|z| there(x, z)))
        };
        let got = match want {
            _ if !h.full => return false,
            FullStatus::EntityTicking if around(2) => FullStatus::EntityTicking,
            FullStatus::EntityTicking | FullStatus::BlockTicking if around(1) => FullStatus::BlockTicking,
            _ => FullStatus::Full,
        };
        let h = self.holders.get_mut(&c).expect("just seen");
        if got >= FullStatus::BlockTicking && !std::mem::replace(&mut h.ticking, true) {
            self.events.push(Event::Unpacked(c));
        }
        if self.visibility(c) != Visibility::of(got) {
            self.set_visibility(c, Visibility::of(got));
        }
        got == want
    }

    /// What the server does between two ticks, until there is no more to do; chunks still being
    /// read are waited for if `hurry`. Whether any level changed.
    pub(super) fn settle(&mut self, hurry: bool) -> bool {
        let mut changed = false;
        loop {
            let mut any = self.run_updates();
            // `ThrottlingChunkTaskDispatcher` takes the nearest chunks first.
            let mut requests = std::mem::take(&mut self.requests);
            requests.sort_by_key(|r| r.0);
            for (_, c, add) in requests {
                let sees = self.viewing.levels.get(c).is_some_and(|l| *l <= self.view_distance);
                any |= if !add {
                    self.remove_ticket(c, TicketType::PlayerLoading, ENTITY_TICKING)
                } else {
                    sees && self.add_ticket(c, TicketType::PlayerLoading, ENTITY_TICKING)
                };
            }
            let promoting = std::mem::take(&mut self.promoting);
            for &c in &promoting {
                if self.holders.get(&c).is_some_and(|h| hurry || h.due <= self.now) {
                    self.make_full(c);
                }
            }
            for c in promoting {
                if !self.promote(c) {
                    self.promoting.push(c);
                } else if let Some(h) = self.holders.get_mut(&c) {
                    h.promoting = false;
                }
            }
            if !any {
                return changed;
            }
            changed = true;
        }
    }

    /// `setUnsavedListener`'s listener.
    fn save_eagerly(&mut self, c: Chunk) {
        if !self.eager.contains(&c) {
            self.eager.push(c);
        }
    }

    /// `ChunkAccess.markUnsaved`.
    pub(super) fn mark(&mut self, c: Chunk) {
        if self.holders.get_mut(&c).is_some_and(|h| h.registered && !std::mem::replace(&mut h.unsaved, true)) {
            self.save_eagerly(c);
        }
    }

    /// `ChunkHolder.sectionLightChanged`, for a chunk that may be read up to `INITIALIZE_LIGHT`.
    pub(super) fn light_changed(&mut self, c: Chunk) {
        if self.holders.get(&c).is_some_and(|h| h.level <= FULL + 1) {
            self.mark(c);
        }
    }

    /// `ChunkMap.saveChunksEagerly`: the chunks to save now.
    pub(super) fn eager_saves(&mut self) -> Vec<Chunk> {
        let mut saved = Vec::new();
        for c in std::mem::take(&mut self.eager) {
            let h = self.holders.get_mut(&c);
            if saved.len() == SAVES_PER_TICK {
                self.eager.push(c);
            } else if let Some(h) = h.filter(|h| h.unsaved) {
                if h.save(self.now) { saved.push(c) } else { self.eager.push(c) }
            }
        }
        saved
    }

    /// The end of `MinecraftServer.tickServer`, with `ChunkMap.saveAllChunks` when it is time: the
    /// chunks to save now.
    pub(super) fn end_tick(&mut self) -> Vec<Chunk> {
        self.now += 1;
        self.autosave_in = self.autosave_in.saturating_sub(1);
        if self.autosave_in > 0 {
            return Vec::new();
        }
        self.autosave_in = AUTOSAVE_INTERVAL;
        self.run_updates();
        let mut saved = Vec::new();
        for (&c, h) in &mut self.holders {
            h.next_save = 0;
            if h.save(self.now) {
                saved.push(c);
            }
        }
        saved
    }

    /// The chunks a server that stops does not save: they are as they were saved last.
    pub(super) fn unmarked(&self) -> Vec<Chunk> {
        let mut all: Vec<Chunk> =
            self.holders.iter().filter(|(_, h)| h.registered && !h.unsaved).map(|(c, _)| *c).collect();
        all.sort_unstable();
        all
    }

    /// `ServerChunkCache.getChunk` for a chunk that must be there: loaded now if it is not, and
    /// kept until the second tick from now. Whether any level changed.
    pub(super) fn load(&mut self, c: Chunk) -> bool {
        self.add_ticket(c, TicketType::Unknown, FULL);
        let changed = !self.has_chunk(c) && self.run_updates();
        self.make_full(c);
        changed
    }

    /// `ServerChunkCache.hasChunk`.
    pub(super) fn has_chunk(&self, c: Chunk) -> bool {
        self.holders.get(&c).is_some_and(|h| h.level <= FULL)
    }

    /// `ServerChunkCache.getChunkNow`.
    pub(super) fn chunk_now(&self, c: Chunk) -> bool {
        self.holders.get(&c).is_some_and(|h| h.full)
    }

    /// `LevelChunk.getFullStatus`.
    pub(super) fn full_status(&self, c: Chunk) -> FullStatus {
        self.holders.get(&c).map_or(FullStatus::Inaccessible, |h| status_of(h.level))
    }

    /// Whether the chunk's block entities and scheduled ticks are in the level.
    pub(super) fn registered(&self, c: Chunk) -> bool {
        self.holders.get(&c).is_some_and(|h| h.registered)
    }

    /// `DistanceManager.getChunkLevel`.
    pub(super) fn level(&self, c: Chunk, simulation: bool) -> i32 {
        if simulation {
            self.simulated.get(c).copied().unwrap_or(SIMULATION_MAX)
        } else {
            self.holders.get(&c).map_or(MAX_LEVEL + 1, |h| h.level)
        }
    }

    /// `inBlockTickingRange`.
    pub(super) fn in_block_ticking_range(&self, c: Chunk) -> bool {
        self.level(c, true) <= 32
    }

    /// `inEntityTickingRange`.
    pub(super) fn in_entity_ticking_range(&self, c: Chunk) -> bool {
        self.level(c, true) <= ENTITY_TICKING
    }

    /// `ChunkHolder.getTickingChunk() != null`.
    fn ticking_chunk(&self, c: Chunk) -> bool {
        self.holders.get(&c).is_some_and(|h| h.ticking)
    }

    /// `ServerLevel.areEntitiesLoaded`.
    pub(super) fn entities_loaded(&self, c: Chunk) -> bool {
        self.entity_loads.get(&c) == Some(&EntityLoad::Loaded)
    }

    /// `ServerLevel.isPositionTickingWithEntitiesLoaded`.
    pub(super) fn runs_scheduled_ticks(&self, c: Chunk) -> bool {
        self.entities_loaded(c) && self.in_block_ticking_range(c) && self.ticking_chunk(c)
    }

    /// `Level.tickBlockEntities` with `LevelChunk.isTicking`, but for the world border.
    pub(super) fn ticks_block_entities(&self, c: Chunk) -> bool {
        self.in_block_ticking_range(c) && self.full_status(c) >= FullStatus::BlockTicking && self.entities_loaded(c)
    }

    /// `chunkVisibility`.
    pub(super) fn visibility(&self, c: Chunk) -> Visibility {
        self.visible.get(&c).map_or(Visibility::Hidden, |v| v.0)
    }

    /// How many times a chunk changed its visibility.
    pub(super) fn changes(&self) -> u64 {
        self.changes
    }

    /// When the chunk got its visibility, to order those that changed.
    pub(super) fn visible_since(&self, c: Chunk) -> u64 {
        self.visible.get(&c).map_or(0, |v| v.1)
    }

    /// `ChunkMap.forEachBlockTickingChunk`, in the order of `SimulationChunkTracker.chunks`.
    pub(super) fn block_ticking_chunks(&self) -> Vec<Chunk> {
        let near = self.simulated.iter().filter(|(_, l)| **l <= ENTITY_TICKING);
        near.map(|(c, _)| c).filter(|&c| self.ticking_chunk(c)).collect()
    }

    /// `DistanceManager.getSpawnCandidateChunks`, those `collectSpawningChunks` finds ticking.
    pub(super) fn spawn_candidates(&self) -> Vec<Chunk> {
        self.spawning.levels.iter().map(|(c, _)| c).filter(|&c| self.ticking_chunk(c)).collect()
    }

    /// `getNaturalSpawnChunkCount`.
    pub(super) fn spawn_chunk_count(&self) -> usize {
        self.spawning.levels.iter().count()
    }

    /// `ChunkMap.processUnloads`: the chunks past the last level go; those whose block entities
    /// and ticks are in the level, each with whether it is saved.
    pub(super) fn drop_chunks(&mut self) -> Vec<(Chunk, bool)> {
        let gone = std::mem::take(&mut self.to_drop);
        let dropped = gone.into_iter().filter_map(|c| Some((c, self.holders.remove(&c)?)));
        dropped.filter(|(_, h)| h.registered).map(|(c, h)| (c, h.unsaved)).collect()
    }
}
