//! Which chunks are loaded and which run: the tickets that ask for them, and what happens at the
//! edges of what they reach.
//!
//! Without [`Rules::chunks`] every chunk is loaded and runs, whatever its tickets say; they are
//! only kept. With it, each part of a tick runs where the game runs it:
//!
//! - scheduled ticks, block events and block entities in chunks that tick blocks, entities and
//!   random ticks in those that tick entities, and natural spawning near players;
//! - reading a block of a chunk that is not loaded loads it, for two ticks at least, and it stays
//!   where nothing in it runs; what asks first whether the chunk is there does nothing;
//! - a chunk no ticket reaches is saved and read again when one does: what the game does not save
//!   is lost, and its scheduled ticks wait for as long as they had left.
//!
//! What the game does on other threads is done here before the next tick begins, and there is
//! always time to unload. Chunks far from the edge act as if they were always there.
//!
//! [`Rules::chunks`]: crate::Rules::chunks

mod graph;
mod state;
pub(crate) mod table;
mod ticket;

pub(crate) use table::Chunk;
pub use ticket::TicketType;

use crate::Sim;
use crate::entity::{Entity, EntityKind};
use crate::projectile::Throwable;
use crate::world::FxMap;
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use serde::{Deserialize, Serialize};
use state::{EntityLoad, Event, State, Visibility};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use ticket::{ENTITY_TICKING, FULL};

/// What loads chunks and how far players keep them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChunkRules {
    /// `view-distance` of `server.properties`: how far around a player chunks are loaded.
    pub view_distance: i32,
    /// `simulation-distance` of `server.properties`: how far around a player they run.
    pub simulation_distance: i32,
    /// The chunks force-loaded from the start, as `/forceload` leaves them.
    pub forced: Vec<(i32, i32)>,
}

impl Default for ChunkRules {
    fn default() -> ChunkRules {
        ChunkRules { view_distance: 10, simulation_distance: 10, forced: Vec::new() }
    }
}

/// `FullChunkStatus`: how much of what is in a chunk runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FullStatus {
    /// Not loaded.
    Inaccessible,
    /// Its blocks can be read and changed, but nothing in it runs.
    Full,
    BlockTicking,
    EntityTicking,
}

/// How many ticks a level runs its entities and block entities for once nothing keeps it active.
const EMPTY_TICKS: u32 = 300;

/// The chunks of one level.
#[derive(Clone)]
pub(crate) struct Chunks {
    /// Whether chunks that are not loaded do not run.
    pub(crate) on: bool,
    state: RefCell<State>,
    /// The chunk read last, whose `unknown` ticket is as new as it can be.
    last: Cell<Option<Chunk>>,
    /// `entityTickList`.
    tick_list: Vec<u64>,
    /// How many times a chunk had changed its visibility when `tick_list` was last brought up to
    /// date.
    seen: u64,
    /// The entities of chunks that are not loaded, which nothing finds: those still in memory,
    /// then those saved.
    hidden: BTreeMap<Chunk, Vec<Entity>>,
    saved: FxMap<Chunk, Vec<Nbt>>,
    /// `getLastSectionPos` of the players that load chunks.
    players: BTreeMap<u64, Chunk>,
    /// `ThrownEnderpearl.ticketTimer`.
    pearls: FxMap<u64, i64>,
    /// `ServerLevel.emptyTime`.
    empty_time: u32,
    /// Whether `on` comes back once the server has started again.
    reopens: bool,
}

fn chunk_of(pos: Pos) -> Chunk {
    (pos.x >> 4, pos.z >> 4)
}

fn chunk_at(pos: [f64; 3]) -> Chunk {
    ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
}

impl Chunks {
    pub(crate) fn new(rules: Option<&ChunkRules>) -> Chunks {
        let on = rules.is_some();
        let rules = rules.cloned().unwrap_or_default();
        let mut state = State::new(&rules, on);
        for &c in &rules.forced {
            state.add_ticket(c, TicketType::Forced, ENTITY_TICKING);
        }
        Chunks {
            on,
            state: RefCell::new(state),
            last: Cell::new(None),
            tick_list: Vec::new(),
            seen: 0,
            hidden: BTreeMap::new(),
            saved: FxMap::default(),
            players: BTreeMap::new(),
            pearls: FxMap::default(),
            empty_time: 0,
            reopens: false,
        }
    }

    /// `ServerLevel.isPositionTickingWithEntitiesLoaded`: whether the chunk's scheduled ticks run.
    pub(crate) fn runs_scheduled_ticks(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().runs_scheduled_ticks(c)
    }

    /// `ServerLevel.shouldTickBlocksAt`.
    pub(crate) fn runs_block_events(&self, pos: Pos) -> bool {
        !self.on || self.state.borrow().in_block_ticking_range(chunk_of(pos))
    }

    /// `LevelChunk.isTicking`, but for the world border.
    pub(crate) fn runs_block_entities(&self, pos: Pos) -> bool {
        !self.on || self.state.borrow().ticks_block_entities(chunk_of(pos))
    }

    /// Whether the block entities and scheduled ticks of the chunk at `pos` are in the level.
    pub(crate) fn registered(&self, pos: Pos) -> bool {
        !self.on || self.state.borrow().registered(chunk_of(pos))
    }

    /// `ServerLevel.shouldTickBlocksAt` and its like for entities: `inEntityTickingRange`.
    pub(crate) fn in_entity_ticking_range(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().in_entity_ticking_range(c)
    }

    /// `ServerLevel.canSpawnEntitiesInChunk`, but for the world border: the entities there tick.
    pub(crate) fn spawns_entities(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().visibility(c) == Visibility::Ticking
    }

    /// `LevelReader.hasChunk`.
    pub(crate) fn has(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().has_chunk(c)
    }

    /// Whether the level runs its entities, block entities and dragon fight.
    pub(crate) fn active(&self) -> bool {
        self.empty_time < EMPTY_TICKS
    }

    /// `ChunkMap.forEachBlockTickingChunk`: the chunks that get random ticks, in order.
    pub(crate) fn block_ticking(&self) -> Vec<Chunk> {
        self.state.borrow().block_ticking_chunks()
    }

    /// The chunks `collectSpawningChunks` goes through, and `getNaturalSpawnChunkCount`.
    pub(crate) fn spawning(&self) -> (Vec<Chunk>, usize) {
        let state = self.state.borrow();
        (state.spawn_candidates(), state.spawn_chunk_count())
    }

    /// The entities to tick, in the order of the tick list.
    pub(crate) fn tick_list(&self) -> Vec<u64> {
        self.tick_list.clone()
    }
}

impl Sim {
    /// `ServerChunkCache.addTicketWithRadius`: loads the chunk `(cx, cz)` and those up to
    /// `radius` away.
    pub fn add_ticket_with_radius(&mut self, kind: TicketType, (cx, cz): (i32, i32), radius: i32) {
        self.chunks.state.get_mut().add_ticket((cx, cz), kind, FULL - radius);
    }

    /// `ServerChunkCache.removeTicketWithRadius`.
    pub fn remove_ticket_with_radius(&mut self, kind: TicketType, (cx, cz): (i32, i32), radius: i32) {
        self.chunks.state.get_mut().remove_ticket((cx, cz), kind, FULL - radius);
    }

    /// `Entity.placePortalTicket`, in this level.
    pub fn place_portal_ticket(&mut self, pos: Pos) {
        self.add_ticket_with_radius(TicketType::Portal, chunk_of(pos), 3);
    }

    /// `ServerLevel.setChunkForced`: whether that changed anything.
    pub fn set_chunk_forced(&mut self, chunk: (i32, i32), forced: bool) -> bool {
        let state = self.chunks.state.get_mut();
        if forced {
            let added = state.add_ticket(chunk, TicketType::Forced, ENTITY_TICKING);
            // `getChunk`: it is there at once, and runs once it is ready to.
            if added && self.chunks.on {
                state.load(chunk);
            }
            added
        } else {
            state.remove_ticket(chunk, TicketType::Forced, ENTITY_TICKING)
        }
    }

    /// `ServerLevel.getForceLoadedChunks`, in order of their coordinates.
    pub fn forced_chunks(&self) -> Vec<(i32, i32)> {
        self.chunks.state.borrow().tickets.forced()
    }

    /// `LevelChunk.getFullStatus` of the chunk `(cx, cz)`; without [`Rules::chunks`] every chunk
    /// ticks its entities.
    ///
    /// [`Rules::chunks`]: crate::Rules::chunks
    pub fn chunk_status(&self, cx: i32, cz: i32) -> FullStatus {
        if self.chunks.on { self.chunks.state.borrow().full_status((cx, cz)) } else { FullStatus::EntityTicking }
    }

    /// The levels tickets give the chunk `(cx, cz)`: for loading and for running.
    pub fn chunk_levels(&self, cx: i32, cz: i32) -> (i32, i32) {
        let state = self.chunks.state.borrow();
        (state.level((cx, cz), false), state.level((cx, cz), true))
    }

    /// `LevelReader.hasChunkAt`.
    pub(crate) fn has_chunk_at(&self, pos: Pos) -> bool {
        self.chunks.has(chunk_of(pos))
    }

    /// `ExecuteCommand.isChunkLoaded`: the chunk ticks entities, and has them.
    pub(crate) fn chunk_loaded(&self, pos: Pos) -> bool {
        let (x, z) = chunk_of(pos);
        self.chunk_status(x, z) == FullStatus::EntityTicking
            && (!self.chunks.on || self.chunks.state.borrow().entities_loaded((x, z)))
    }

    /// `ServerLevel.isPositionEntityTicking`.
    pub(crate) fn entities_tick_at(&self, pos: Pos) -> bool {
        self.chunks.spawns_entities(chunk_of(pos)) && self.chunks.in_entity_ticking_range(chunk_of(pos))
    }

    /// `VibrationSystem.Ticker.areAdjacentChunksTicking`.
    pub(crate) fn adjacent_chunks_ticking(&self, pos: Pos) -> bool {
        let (x, z) = chunk_of(pos);
        let around = (x - 1..=x + 1).flat_map(|x| (z - 1..=z + 1).map(move |z| (x, z)));
        !self.chunks.on || around.into_iter().all(|c| self.chunks.has(c) && self.chunks.state.borrow().in_block_ticking_range(c))
    }

    /// `LevelReader.hasChunksAt`, by the blocks at two corners.
    pub(crate) fn has_chunks_at(&self, a: Pos, b: Pos) -> bool {
        let (lo, hi) = (chunk_of(a), chunk_of(b));
        !self.chunks.on || (lo.0..=hi.0).all(|x| (lo.1..=hi.1).all(|z| self.chunks.has((x, z))))
    }

    /// The block at `pos` as it stands, which loads nothing: what looks at the simulator from
    /// outside reads through this.
    pub fn peek(&self, pos: Pos) -> StateId {
        self.world.get(pos)
    }

    /// `Level.getChunkAt` of the chunk at `pos`: loads it if it is not, and keeps it a while.
    pub(crate) fn touch_chunk(&self, pos: Pos) {
        let c = chunk_of(pos);
        if self.chunks.last.get() == Some(c) || !self.in_bounds(pos) {
            return;
        }
        self.chunks.state.borrow_mut().load(c);
        self.chunks.last.set(Some(c));
    }

    /// Does what the server does between two ticks: chunks follow their tickets.
    pub fn settle_chunks(&mut self) {
        if !self.chunks.on {
            return;
        }
        self.track_players();
        self.chunks.last.set(None);
        self.chunks.state.get_mut().settle();
        self.note_chunk_timing();
        self.flush_chunks();
        self.sync_entities();
    }

    /// Loads what the tickets ask for with its entities, as if the server had run a while before
    /// the first tick; without [`Rules::chunks`] there is nothing to do.
    ///
    /// [`Rules::chunks`]: crate::Rules::chunks
    pub fn load_chunks(&mut self) {
        self.each_level(|s| {
            s.settle_chunks();
            s.tick_entity_manager();
        });
    }

    /// The head of `ServerChunkCache.tick`: tickets run out, and what they kept stops.
    pub(crate) fn tick_tickets(&mut self) {
        self.chunks.last.set(None);
        let state = self.chunks.state.get_mut();
        state.purge();
        if self.chunks.on {
            state.run_updates();
            self.note_chunk_timing();
            self.flush_chunks();
            self.sync_entities();
        }
    }

    /// `ChunkMap.tick`: chunks past the last level are saved and go.
    pub(crate) fn unload_chunks(&mut self) {
        if !self.chunks.on {
            return;
        }
        self.chunks.last.set(None);
        for c in self.chunks.state.get_mut().drop_chunks() {
            // Saving reads the chunk without loading it again.
            self.chunks.last.set(Some(c));
            // Block entities as they are after being saved and read: what is not saved is as new.
            let list = self.save_block_entities(c);
            for &(p, _) in &list {
                self.bes.remove(p);
            }
            self.read_block_entities(list);
            self.ticks.unload(c, self.time);
            self.fluid_ticks.unload(c, self.time);
        }
        self.chunks.last.set(None);
    }

    /// Notes what the game decides by how fast its other threads are.
    fn note_chunk_timing(&mut self) {
        if self.ran == 0 || self.chunks.state.get_mut().changes() == self.chunks.seen {
            return;
        }
        self.note(
            Pos::default(),
            "chunks load and unload here before the next tick begins; in the game that takes as many ticks as its \
             other threads need",
        );
        if self.p.data.has_mod("moonrise") {
            self.note(
                Pos::default(),
                "Moonrise replaces how the game loads chunks; the simulator does it as the game without it does",
            );
        }
    }

    /// Starts what was loaded since this was last called.
    pub(crate) fn flush_chunks(&mut self) {
        if !self.chunks.on {
            return;
        }
        for e in std::mem::take(&mut self.chunks.state.get_mut().events) {
            match e {
                Event::Registered(c) => self.start_block_entities(c),
                // `LevelChunk.unpackTicks`.
                Event::Unpacked(c) => {
                    self.ticks.unpack(c, self.time);
                    self.fluid_ticks.unpack(c, self.time);
                }
            }
        }
    }

    /// `ChunkMap.move` for each player: chunks follow who is there.
    fn track_players(&mut self) {
        let spectators = self.rule_on("spectators_generate_chunks", true);
        let mut now = BTreeMap::new();
        for j in self.player_indices() {
            if spectators || !self.is_spectator(j) {
                now.insert(self.entities[j].uid, chunk_at(self.entities[j].pos));
            }
        }
        let was = std::mem::replace(&mut self.chunks.players, now.clone());
        let state = self.chunks.state.get_mut();
        let ids: std::collections::BTreeSet<u64> = was.keys().chain(now.keys()).copied().collect();
        for uid in ids {
            let (old, new) = (was.get(&uid), now.get(&uid));
            if old != new {
                old.inspect(|c| state.remove_player(**c));
                new.inspect(|c| state.add_player(**c));
            }
        }
    }

    /// `ServerLevel.tick`'s `emptyTime`.
    pub(crate) fn count_empty_time(&mut self) {
        let chunks = &mut self.chunks;
        if !chunks.on || chunks.state.get_mut().tickets.keeps_dimension_active() {
            chunks.empty_time = 0;
        }
        chunks.empty_time += 1;
    }

    /// `ServerLevel.resetEmptyTime`, as what comes from another level does.
    pub(crate) fn reset_empty_time(&mut self) {
        self.chunks.empty_time = 0;
    }

    /// The end of `ThrownEnderpearl.tick`: a player's pearl keeps the chunks around it for as
    /// long as it flies.
    pub(crate) fn pearl_ticket(&mut self, uid: u64, before: [f64; 3]) {
        let Some(i) = self.index_of(uid).filter(|&i| self.entities[i].alive) else {
            self.chunks.pearls.remove(&uid);
            return;
        };
        let timer = self.chunks.pearls.entry(uid).or_insert(0);
        *timer -= 1;
        let now = chunk_at(self.entities[i].pos);
        let due = *timer <= 0 || now != chunk_at(before);
        let owner = self.entities[i].owner.and_then(|u| self.find_entity(u));
        if due && owner.is_some_and(|o| self.is_player(o)) {
            // `registerAndUpdateEnderPearlTicket`.
            self.reset_empty_time();
            self.add_ticket_with_radius(TicketType::EnderPearl, now, 2);
            self.chunks.pearls.insert(uid, TicketType::EnderPearl.timeout() - 1);
        }
    }

    /// `EnderDragonFight.isArenaLoaded`, whose corners are all it looks at in z.
    pub(crate) fn arena_loaded(&self) -> bool {
        if !self.chunks.on {
            return true;
        }
        let state = self.chunks.state.borrow();
        (-8..=8).all(|x| state.full_status((x, 8)) >= FullStatus::BlockTicking)
            && (-1..=1).all(|x| (-1..=1).all(|z| state.entities_loaded((x, z))))
    }

    /// The entity `j` rides on, at the bottom, or itself.
    fn bottom_vehicle(&self, mut j: usize) -> usize {
        while let Some(v) = self.entities[j].vehicle.and_then(|u| self.index_of(u)) {
            j = v;
        }
        j
    }

    /// Whether entity `i` is ticked where it stands: `ServerLevel.tick` leaves out all but
    /// players past the simulation distance.
    pub(crate) fn entity_runs(&self, i: usize) -> bool {
        !self.chunks.on || self.is_player(i) || self.chunks.in_entity_ticking_range(chunk_at(self.entities[i].pos))
    }

    /// Whether entity `i` is no longer where its chunk's entities belong: after it moved.
    pub(crate) fn entity_out_of_place(&self, i: usize) -> bool {
        let c = chunk_at(self.entities[i].pos);
        self.chunks.on && self.chunks.state.borrow().visibility(c) != Visibility::Ticking
    }

    /// `PersistentEntitySectionManager`'s callbacks: entities in chunks that came to be seen are
    /// found again, those in chunks that are not loaded are hidden, and the tick list holds those
    /// in chunks that tick entities. Players are always there. A vehicle takes its riders along.
    pub(crate) fn sync_entities(&mut self) {
        if !self.chunks.on {
            return;
        }
        let state = self.chunks.state.get_mut();
        let mut shown: Vec<Chunk> =
            self.chunks.hidden.keys().copied().filter(|&c| state.visibility(c) != Visibility::Hidden).collect();
        shown.sort_by_key(|&c| state.visible_since(c));
        for c in shown {
            self.entities.extend(self.chunks.hidden.remove(&c).unwrap_or_default());
        }
        let roots: Vec<usize> = (0..self.entities.len()).map(|j| self.bottom_vehicle(j)).collect();
        let carried: HashSet<usize> = self.player_indices().into_iter().map(|j| roots[j]).collect();
        let state = self.chunks.state.borrow();
        let listed: HashSet<u64> = self.chunks.tick_list.iter().copied().collect();
        let (mut ticking, mut new, mut hide) = (HashSet::new(), Vec::new(), BTreeMap::new());
        for j in 0..self.entities.len() {
            let c = chunk_at(self.entities[roots[j]].pos);
            let uid = self.entities[j].uid;
            let visibility = state.visibility(c);
            if visibility == Visibility::Ticking || self.is_player(j) {
                ticking.insert(uid);
                if !listed.contains(&uid) {
                    let since = state.visible_since(c);
                    let e = &self.entities[j];
                    new.push((if since > self.chunks.seen { since } else { u64::MAX }, e.section, e.arrived, uid));
                }
            } else if visibility == Visibility::Hidden && !carried.contains(&roots[j]) && self.entities[j].alive {
                hide.insert(uid, c);
            }
        }
        let seen = state.changes();
        drop(state);
        // Those that arrived by themselves come in the order they did, after the chunks that
        // changed, each by its sections.
        new.sort_by_key(|&(since, section, arrived, _)| {
            let by_section = if since == u64::MAX { (0, 0, 0) } else { (section.1, section.0, section.2) };
            (since, by_section, arrived)
        });
        self.chunks.seen = seen;
        self.chunks.tick_list.retain(|u| ticking.contains(u));
        self.chunks.tick_list.extend(new.into_iter().map(|n| n.3));
        if !hide.is_empty() {
            let (gone, kept): (Vec<_>, Vec<_>) =
                std::mem::take(&mut self.entities).into_iter().partition(|e| hide.contains_key(&e.uid));
            self.entities = kept;
            for e in gone {
                self.chunks.hidden.entry(hide[&e.uid]).or_default().push(e);
            }
        }
    }

    /// `PersistentEntitySectionManager.tick`: the entities asked for arrive, and those of chunks
    /// that are not loaded are saved.
    pub(crate) fn tick_entity_manager(&mut self) {
        if !self.chunks.on {
            return;
        }
        for c in std::mem::take(&mut self.chunks.state.get_mut().inbox) {
            for tag in self.chunks.saved.remove(&c).unwrap_or_default() {
                self.load_entity(&tag, None);
            }
            self.chunks.state.get_mut().entity_loads.insert(c, EntityLoad::Loaded);
        }
        self.sync_entities();
        let state = self.chunks.state.get_mut();
        let mut store = Vec::new();
        for c in std::mem::take(&mut state.to_unload) {
            let held = self.chunks.hidden.contains_key(&c);
            match state.entity_loads.get(&c) {
                Some(EntityLoad::Pending) => {
                    state.to_unload.insert(c);
                    continue;
                }
                // `storeChunkSections` reads what was saved before it adds to it.
                None if held => {
                    state.request_entities(c);
                    state.to_unload.insert(c);
                    continue;
                }
                _ => {}
            }
            state.entity_loads.remove(&c);
            store.push(c);
        }
        for c in store {
            self.store_entities(c);
        }
    }

    /// Saves the hidden entities of chunk `c` and takes them out of memory.
    fn store_entities(&mut self, c: Chunk) {
        self.chunks.last.set(Some(c));
        let from = self.entities.len();
        let group = self.chunks.hidden.remove(&c).unwrap_or_default();
        self.entities.extend(group);
        let (mut tags, mut kept) = (Vec::new(), Vec::new());
        for j in from..self.entities.len() {
            let id = self.entity_type_id(j);
            // `EntityType.Builder.noSave`.
            if crate::living::NOT_SAVED.contains(&&*id) {
                kept.push(self.entities[j].uid);
                continue;
            }
            if let Nbt::Compound(mut m) = self.saved_entity(j) {
                // The simulator's own number goes on standing for the entity.
                if let Some(k) = m.get("UUID").and_then(crate::load::uuid) {
                    self.uuids.insert(k, self.entities[j].uid);
                }
                if self.entities[j].vehicle.is_none() {
                    m.insert("id".into(), Nbt::String(id));
                    tags.push(Nbt::Compound(m));
                }
            }
        }
        // What is not saved stays in memory.
        let left: Vec<Entity> = self.entities.drain(from..).filter(|e| kept.contains(&e.uid)).collect();
        if !left.is_empty() {
            self.chunks.hidden.insert(c, left);
        }
        if !tags.is_empty() {
            self.chunks.saved.entry(c).or_default().extend(tags);
        }
        self.chunks.last.set(None);
    }

    /// The server stops: everything is where a save finds it, and until [`Sim::reopen_chunks`]
    /// all of it can be reached.
    pub(crate) fn close_chunks(&mut self) {
        let chunks = &mut self.chunks;
        chunks.reopens = std::mem::replace(&mut chunks.on, false);
        chunks.last.set(None);
        chunks.tick_list.clear();
        chunks.seen = 0;
        chunks.players.clear();
        chunks.pearls.clear();
        chunks.empty_time = 0;
        self.entities.extend(std::mem::take(&mut chunks.hidden).into_values().flatten());
        if chunks.reopens {
            self.ticks.unload_all(self.time);
            self.fluid_ticks.unload_all(self.time);
        }
    }

    /// `MinecraftServer.prepareLevels`: the saved tickets load their chunks again, and the
    /// players theirs.
    pub(crate) fn reopen_chunks(&mut self) {
        self.chunks.on = std::mem::take(&mut self.chunks.reopens);
        self.chunks.state.get_mut().reopen(self.chunks.on);
        // `ServerPlayer.loadAndSpawnEnderPearl`.
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            let pearl = matches!(e.kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. });
            let (at, owner) = (chunk_at(e.pos), e.owner);
            if pearl && owner.and_then(|u| self.find_entity(u)).is_some_and(|o| self.is_player(o)) {
                self.add_ticket_with_radius(TicketType::EnderPearl, at, 2);
            }
        }
        if !self.chunks.on {
            return;
        }
        for p in self.bes.ticking() {
            self.bes.stop(p);
        }
        self.settle_chunks();
        for c in self.chunks.hidden.keys().copied().collect::<Vec<_>>() {
            self.store_entities(c);
        }
        self.tick_entity_manager();
    }

    /// How many entities chunks that are not loaded hold.
    pub fn unloaded_entities(&self) -> usize {
        self.chunks.hidden.values().map(Vec::len).sum::<usize>() + self.chunks.saved.values().map(Vec::len).sum::<usize>()
    }
}
