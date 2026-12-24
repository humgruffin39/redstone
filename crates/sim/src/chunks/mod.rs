//! Without [`Rules::chunks`](crate::Rules::chunks) every chunk is loaded and runs. What the game
//! does on other threads is done before the next tick, or [`ChunkRules::load_delay`] ticks later.
//! A chunk unloaded unmarked comes back as it was saved last.

mod graph;
mod moonrise;
mod state;
pub(crate) mod table;
mod ticket;

pub(crate) use table::Chunk;
pub use ticket::TicketType;

use crate::Sim;
use crate::entity::{Entity, EntityKind};
use crate::projectile::Throwable;
use crate::ticks::SavedTick;
use crate::world::FxMap;
use rdk_core::Pos;
use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::Nbt;
use serde::{Deserialize, Serialize};
use state::{EntityLoad, Event, State, Visibility};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use ticket::{ENTITY_TICKING, FULL};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChunkSystem {
    Vanilla,
    /// The code of the mod Moonrise, as of version 1.2.3.
    Moonrise,
}

impl ChunkSystem {
    pub fn of(data: &GameData) -> ChunkSystem {
        if data.has_mod("moonrise") { ChunkSystem::Moonrise } else { ChunkSystem::Vanilla }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChunkRules {
    /// `view-distance` of `server.properties`: how far around a player chunks are loaded.
    pub view_distance: i32,
    /// `simulation-distance` of `server.properties`: how far around a player they run.
    pub simulation_distance: i32,
    /// The chunks force-loaded from the start.
    pub forced: Vec<(i32, i32)>,
    /// How many ticks other threads take to read a chunk or its entities. What needs a block at
    /// once does not wait for them.
    pub load_delay: u32,
    /// How many ticks go by before the server saves all chunks for the first time.
    pub autosave_in: u32,
    /// `None` takes what the game data's mods make it.
    pub system: Option<ChunkSystem>,
}

impl Default for ChunkRules {
    fn default() -> ChunkRules {
        ChunkRules {
            view_distance: 10,
            simulation_distance: 10,
            forced: Vec::new(),
            load_delay: 0,
            autosave_in: state::AUTOSAVE_INTERVAL,
            system: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FullStatus {
    Inaccessible,
    /// Its blocks can be read and changed, but nothing in it runs.
    Full,
    BlockTicking,
    EntityTicking,
}

/// How many ticks a level runs its entities and block entities for once nothing keeps it active.
const EMPTY_TICKS: u32 = 300;

/// The blocks are left out, as a chunk whose blocks changed is always saved.
#[derive(Clone)]
struct Saved {
    block_entities: Vec<(Pos, Nbt)>,
    ticks: Vec<SavedTick>,
    fluid_ticks: Vec<SavedTick>,
    inhabited: i64,
}

#[derive(Clone)]
pub(crate) struct Chunks {
    /// When false, every chunk runs, loaded or not.
    pub(crate) on: bool,
    pub(crate) system: ChunkSystem,
    state: RefCell<State>,
    /// The chunks read last, which take no new ticket.
    last: Cell<[Option<Chunk>; 4]>,
    tick_list: Vec<u64>,
    /// How many times a chunk had changed its visibility when `tick_list` was last updated.
    seen: u64,
    /// The entities of chunks that are not loaded, which nothing finds: those still in memory, then
    /// those saved.
    hidden: BTreeMap<Chunk, Vec<Entity>>,
    saved: FxMap<Chunk, Vec<Nbt>>,
    /// The loaded chunks as they were saved last.
    files: FxMap<Chunk, Saved>,
    /// Where each player that loads chunks was last.
    players: BTreeMap<u64, Chunk>,
    /// `ThrownEnderpearl.ticketTimer`, by entity id.
    pearls: FxMap<u64, i64>,
    /// With Moonrise, the chunks that have an ender pearl in them.
    pearl_chunks: BTreeSet<Chunk>,
    /// How many ticks nothing has kept the level active.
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
    pub(crate) fn new(rules: Option<&ChunkRules>, data: &GameData) -> Chunks {
        let on = rules.is_some();
        let rules = rules.cloned().unwrap_or_default();
        // Where every chunk is loaded only the tickets are kept, which go the game's way.
        let system = if on { rules.system.unwrap_or_else(|| ChunkSystem::of(data)) } else { ChunkSystem::Vanilla };
        let mut state = State::new(&rules, on, system);
        for &c in &rules.forced {
            state.add_ticket(c, TicketType::Forced, ENTITY_TICKING);
        }
        Chunks {
            on,
            system,
            state: RefCell::new(state),
            last: Cell::new([None; 4]),
            tick_list: Vec::new(),
            seen: 0,
            hidden: BTreeMap::new(),
            saved: FxMap::default(),
            files: FxMap::default(),
            players: BTreeMap::new(),
            pearls: FxMap::default(),
            pearl_chunks: BTreeSet::new(),
            empty_time: 0,
            reopens: false,
        }
    }

    pub(crate) fn runs_scheduled_ticks(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().runs_scheduled_ticks(c)
    }

    pub(crate) fn runs_block_events(&self, pos: Pos) -> bool {
        !self.on || self.state.borrow().in_block_ticking_range(chunk_of(pos))
    }

    /// `LevelChunk.isTicking` without its check of the world border.
    pub(crate) fn runs_block_entities(&self, pos: Pos) -> bool {
        !self.on || self.state.borrow().ticks_block_entities(chunk_of(pos))
    }

    /// Whether the chunk's block entities and scheduled ticks are in the level.
    pub(crate) fn registered(&self, pos: Pos) -> bool {
        !self.on || self.state.borrow().registered(chunk_of(pos))
    }

    pub(crate) fn in_entity_ticking_range(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().in_entity_ticking_range(c)
    }

    /// `ServerLevel.canSpawnEntitiesInChunk` without its check of the world border.
    pub(crate) fn spawns_entities(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().visibility(c) == Visibility::Ticking
    }

    pub(crate) fn has(&self, c: Chunk) -> bool {
        !self.on || self.state.borrow().has_chunk(c)
    }

    /// Remembers the chunk it finds, as reading a remembered chunk takes no ticket for it.
    pub(crate) fn now(&self, c: Chunk) -> bool {
        if !self.on {
            return true;
        }
        let last = self.last.get();
        if last.contains(&Some(c)) {
            return true;
        }
        let there = self.state.borrow().chunk_now(c);
        if there {
            self.last.set([Some(c), last[0], last[1], last[2]]);
        }
        there
    }

    /// Lets chunk `c` be read without loading it.
    fn hold(&self, c: Chunk) {
        self.last.set([Some(c), None, None, None]);
    }

    pub(crate) fn active(&self) -> bool {
        self.empty_time < EMPTY_TICKS
    }

    pub(crate) fn block_ticking(&self) -> Vec<Chunk> {
        self.state.borrow().block_ticking_chunks()
    }

    /// The candidates of `collectSpawningChunks`, and `getNaturalSpawnChunkCount`.
    pub(crate) fn spawning(&self) -> (Vec<Chunk>, usize) {
        let state = self.state.borrow();
        (state.spawn_candidates(), state.spawn_chunk_count())
    }

    pub(crate) fn tick_list(&self) -> Vec<u64> {
        self.tick_list.clone()
    }
}

impl Sim {
    /// Loads the chunk and those up to `radius` away.
    pub fn add_ticket_with_radius(&mut self, kind: TicketType, (cx, cz): (i32, i32), radius: i32) {
        self.chunks.state.get_mut().add_ticket((cx, cz), kind, FULL - radius);
    }

    pub fn remove_ticket_with_radius(&mut self, kind: TicketType, (cx, cz): (i32, i32), radius: i32) {
        self.chunks.state.get_mut().remove_ticket((cx, cz), kind, FULL - radius);
    }

    pub fn place_portal_ticket(&mut self, pos: Pos) {
        self.add_ticket_with_radius(TicketType::Portal, chunk_of(pos), 3);
    }

    /// Returns whether that changed anything.
    pub fn set_chunk_forced(&mut self, chunk: (i32, i32), forced: bool) -> bool {
        let state = self.chunks.state.get_mut();
        if forced {
            let added = state.add_ticket(chunk, TicketType::Forced, ENTITY_TICKING);
            // The chunk is there at once, and runs once it is ready to.
            if added && self.chunks.on {
                state.load(chunk);
            }
            added
        } else {
            state.remove_ticket(chunk, TicketType::Forced, ENTITY_TICKING)
        }
    }

    /// In order of their coordinates.
    pub fn forced_chunks(&self) -> Vec<(i32, i32)> {
        self.chunks.state.borrow().tickets.forced()
    }

    pub fn chunk_status(&self, cx: i32, cz: i32) -> FullStatus {
        if self.chunks.on { self.chunks.state.borrow().full_status((cx, cz)) } else { FullStatus::EntityTicking }
    }

    /// The levels for loading and for running.
    pub fn chunk_levels(&self, cx: i32, cz: i32) -> (i32, i32) {
        let state = self.chunks.state.borrow();
        (state.level((cx, cz), false), state.level((cx, cz), true))
    }

    pub(crate) fn has_chunk_at(&self, pos: Pos) -> bool {
        self.chunks.has(chunk_of(pos))
    }

    /// `ExecuteCommand.isChunkLoaded`.
    pub(crate) fn chunk_loaded(&self, pos: Pos) -> bool {
        let (x, z) = chunk_of(pos);
        self.chunk_status(x, z) == FullStatus::EntityTicking
            && self.chunks.now((x, z))
            && (!self.chunks.on || self.chunks.state.borrow().entities_loaded((x, z)))
    }

    pub(crate) fn entities_tick_at(&self, pos: Pos) -> bool {
        self.chunks.spawns_entities(chunk_of(pos)) && self.chunks.in_entity_ticking_range(chunk_of(pos))
    }

    pub(crate) fn adjacent_chunks_ticking(&self, pos: Pos) -> bool {
        let (x, z) = chunk_of(pos);
        let around = (x - 1..=x + 1).flat_map(|x| (z - 1..=z + 1).map(move |z| (x, z)));
        !self.chunks.on
            || around.into_iter().all(|c| self.chunks.now(c) && self.chunks.state.borrow().in_block_ticking_range(c))
    }

    /// `a` is the low corner and `b` the high one.
    pub(crate) fn has_chunks_at(&self, a: Pos, b: Pos) -> bool {
        let (lo, hi) = (chunk_of(a), chunk_of(b));
        !self.chunks.on || (lo.0..=hi.0).all(|x| (lo.1..=hi.1).all(|z| self.chunks.has((x, z))))
    }

    /// Loads nothing; what looks at the simulator from outside reads through this.
    pub fn peek(&self, pos: Pos) -> StateId {
        self.world.get(pos)
    }

    /// Loads the chunk if it is not, and keeps it for a while.
    pub(crate) fn touch_chunk(&self, pos: Pos) {
        let c = chunk_of(pos);
        let last = self.chunks.last.get();
        if last.contains(&Some(c)) || !self.in_bounds(pos) {
            return;
        }
        let changed = self.chunks.state.borrow_mut().load(c);
        let [a, b, d, _] = if changed { [None; 4] } else { last };
        self.chunks.last.set([Some(c), a, b, d]);
    }

    pub(crate) fn mark_unsaved(&mut self, pos: Pos) {
        self.count_unsaved(pos);
        if self.chunks.on {
            self.chunks.state.get_mut().mark(chunk_of(pos));
        }
    }

    /// What the server does between two ticks: chunks follow their tickets.
    pub fn settle_chunks(&mut self) {
        self.settle_chunks_in(false);
    }

    fn settle_chunks_in(&mut self, hurry: bool) {
        if !self.chunks.on {
            return;
        }
        for c in self.light_changes() {
            self.chunks.state.get_mut().light_changed(c);
        }
        self.track_players();
        self.track_pearls();
        if self.chunks.state.get_mut().settle(hurry) {
            self.chunks.last.set([None; 4]);
        }
        self.note_chunk_timing();
        self.flush_chunks();
        self.sync_entities();
    }

    /// Makes it as if the server had run a while before the first tick.
    pub fn load_chunks(&mut self) {
        self.each_level(|s| {
            s.settle_chunks_in(true);
            s.tick_entity_manager(true);
        });
    }

    /// The head of `ServerChunkCache.tick`.
    pub(crate) fn tick_tickets(&mut self) {
        let state = self.chunks.state.get_mut();
        state.purge();
        if self.chunks.on {
            if state.run_updates() {
                self.chunks.last.set([None; 4]);
            }
            self.note_chunk_timing();
            self.flush_chunks();
            self.sync_entities();
        }
    }

    /// `ChunkMap.tick`.
    pub(crate) fn unload_chunks(&mut self) {
        if !self.chunks.on {
            return;
        }
        self.flush_chunks();
        for (c, unsaved) in self.chunks.state.get_mut().drop_chunks() {
            self.chunks.hold(c);
            let now = self.pack_chunk(c);
            let unsaved = unsaved || self.ticks_unsaved(c);
            let file = self.chunks.files.remove(&c).filter(|_| !unsaved);
            if let Some(file) = &file {
                self.note_reverted(&now, file);
            }
            self.read_chunk(c, file.unwrap_or(now));
        }
        let eager = match self.chunks.system {
            ChunkSystem::Vanilla => self.chunks.state.get_mut().eager_saves(),
            ChunkSystem::Moonrise => {
                let state = self.chunks.state.get_mut();
                let gone: Vec<Chunk> = self.chunks.hidden.keys().copied().filter(|&c| !state.held(c)).collect();
                gone.into_iter().for_each(|c| self.store_entities(c));
                self.chunks.state.borrow_mut().autosaves(|c| self.ticks_unsaved(c))
            }
        };
        self.save_chunks(eager);
        self.chunks.last.set([None; 4]);
    }

    pub(crate) fn end_chunk_tick(&mut self) {
        if self.chunks.on {
            let last = self.chunks.last.get();
            let all = self.chunks.state.borrow_mut().end_tick(|c| self.ticks_unsaved(c));
            self.save_chunks(all);
            self.chunks.last.set(last);
        }
    }

    /// With Moonrise a chunk is saved for its scheduled ticks even though nothing marked it.
    fn ticks_unsaved(&self, c: Chunk) -> bool {
        self.chunks.system == ChunkSystem::Moonrise && (self.ticks.unsaved(c) || self.fluid_ticks.unsaved(c))
    }

    fn save_chunks(&mut self, chunks: Vec<Chunk>) {
        for c in chunks {
            self.chunks.hold(c);
            let file = self.pack_chunk(c);
            self.chunks.files.insert(c, file);
            self.ticks.saved(c);
            self.fluid_ticks.saved(c);
        }
    }

    fn pack_chunk(&self, c: Chunk) -> Saved {
        Saved {
            block_entities: self.save_block_entities(c),
            ticks: self.ticks.pack(c, self.time),
            fluid_ticks: self.fluid_ticks.pack(c, self.time),
            inhabited: self.inhabited_time(c.0, c.1),
        }
    }

    /// What is read does not run until [`Sim::flush_chunks`] starts it.
    fn read_chunk(&mut self, c: Chunk, saved: Saved) {
        for p in self.bes.in_chunk(c.0, c.1) {
            self.bes.remove(p);
        }
        self.read_block_entities(saved.block_entities);
        self.ticks.read(c, saved.ticks);
        self.fluid_ticks.read(c, saved.fluid_ticks);
        self.inhabited.insert(c, saved.inhabited);
    }

    /// Notes what a chunk loses that goes as it is `now` and comes back from `file`.
    fn note_reverted(&mut self, now: &Saved, file: &Saved) {
        let without = |a: &[SavedTick], b: &[SavedTick]| {
            a.iter().find(|t| !b.iter().any(|o| (o.pos, o.block) == (t.pos, t.block))).map(|t| t.pos)
        };
        let lost = without(&now.ticks, &file.ticks).or(without(&now.fluid_ticks, &file.fluid_ticks));
        if let Some(p) = lost {
            self.note(
                p,
                "its chunk was unloaded unsaved, as nothing marked it changed: this scheduled tick is lost. When a \
                 chunk is saved depends on the server's clock",
            );
        }
        let again = without(&file.ticks, &now.ticks).or(without(&file.fluid_ticks, &now.fluid_ticks));
        if let Some(p) = again {
            self.note(
                p,
                "its chunk was unloaded unsaved, as nothing marked it changed: this scheduled tick, which has run, \
                 comes back. When a chunk is saved depends on the server's clock",
            );
        }
        let tag = |p: Pos| file.block_entities.iter().find(|(q, _)| *q == p).map(|(_, t)| t);
        let changed = now.block_entities.iter().find(|(p, t)| tag(*p) != Some(t)).map(|(p, _)| *p);
        if let Some(p) = changed {
            self.note(
                p,
                "its chunk was unloaded unsaved, as nothing marked it changed: this block entity goes back to what \
                 was saved last. When a chunk is saved depends on the server's clock",
            );
        }
    }

    /// Notes what the game decides by how fast its other threads are.
    fn note_chunk_timing(&mut self) {
        if self.ran == 0 || self.chunks.state.get_mut().changes() == self.chunks.seen {
            return;
        }
        self.note(
            Pos::default(),
            "chunks load here before the next tick begins, or as many ticks later as `load_delay` says; in the game \
             that takes as long as its other threads need",
        );
        if self.chunks.system != ChunkSystem::of(&self.p.data) {
            let how = match self.chunks.system {
                ChunkSystem::Vanilla => "chunks load and unload here as without Moonrise, which this game has",
                ChunkSystem::Moonrise => "chunks load and unload here as with Moonrise, which this game does not have",
            };
            self.note(Pos::default(), how);
        }
        if self.p.data.has_mod("c2me") {
            self.note(
                Pos::default(),
                "chunks load and unload here as without C2ME, which this game has: it saves other chunks, and what \
                 waits in a chunk that comes back may run a tick later or not at all",
            );
        }
    }

    pub(crate) fn flush_chunks(&mut self) {
        if !self.chunks.on {
            return;
        }
        for e in std::mem::take(&mut self.chunks.state.get_mut().events) {
            match e {
                Event::Registered(c) => {
                    if self.chunks.system == ChunkSystem::Moonrise {
                        for tag in self.chunks.saved.remove(&c).unwrap_or_default() {
                            self.load_entity(&tag, None);
                        }
                    }
                    self.start_block_entities(c);
                }
                Event::Unpacked(c) => {
                    self.ticks.unpack(c, self.time);
                    self.fluid_ticks.unpack(c, self.time);
                }
            }
        }
    }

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
        let ids: BTreeSet<u64> = was.keys().chain(now.keys()).copied().collect();
        for uid in ids {
            let (old, new) = (was.get(&uid), now.get(&uid));
            if old != new {
                old.inspect(|c| state.remove_player(**c));
                new.inspect(|c| state.add_player(**c));
            }
        }
    }

    /// With Moonrise each chunk that has a pearl in it is kept, whoever threw it.
    fn track_pearls(&mut self) {
        if self.chunks.system != ChunkSystem::Moonrise {
            return;
        }
        let all = self.entities.iter().chain(self.chunks.hidden.values().flatten());
        let pearls =
            all.filter(|e| e.alive && matches!(e.kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. }));
        let now: BTreeSet<Chunk> = pearls.map(|e| chunk_at(e.pos)).collect();
        let was = std::mem::replace(&mut self.chunks.pearl_chunks, now.clone());
        let state = self.chunks.state.get_mut();
        for &c in now.difference(&was) {
            state.add_ticket(c, TicketType::EnderPearlTicker, ENTITY_TICKING);
        }
        for &c in was.difference(&now) {
            state.remove_ticket(c, TicketType::EnderPearlTicker, ENTITY_TICKING);
        }
    }

    pub(crate) fn count_empty_time(&mut self) {
        let chunks = &mut self.chunks;
        if !chunks.on || chunks.state.get_mut().tickets.keeps_dimension_active() {
            chunks.empty_time = 0;
        }
        chunks.empty_time += 1;
    }

    pub(crate) fn reset_empty_time(&mut self) {
        self.chunks.empty_time = 0;
    }

    /// `before` is where the pearl was before its tick.
    pub(crate) fn pearl_ticket(&mut self, uid: u64, before: [f64; 3]) {
        let Some(i) = self.index_of(uid).filter(|&i| self.entities[i].alive) else {
            self.chunks.pearls.remove(&uid);
            return;
        };
        let timer = self.chunks.pearls.entry(uid).or_insert(0);
        *timer -= 1;
        let now = chunk_at(self.entities[i].pos);
        let due = *timer <= 0 || now != chunk_at(before);
        if due && self.owned_by_player(i) {
            self.reset_empty_time();
            self.add_ticket_with_radius(TicketType::EnderPearl, now, 2);
            self.chunks.pearls.insert(uid, TicketType::EnderPearl.timeout() - 1);
        }
    }

    /// The owner may be in another level, or dead.
    pub(crate) fn owned_by_player(&self, i: usize) -> bool {
        let owner = self.entities[i].owner.and_then(|u| self.entity_in_levels(u));
        owner.is_some_and(|o| matches!(&o.kind, EntityKind::Living(l) if l.player.is_some()))
    }

    /// As in the game, only the row of chunks at z 8 is asked for its status.
    pub(crate) fn arena_loaded(&self) -> bool {
        if !self.chunks.on {
            return true;
        }
        let state = self.chunks.state.borrow();
        (-8..=8).all(|x| state.full_status((x, 8)) >= FullStatus::BlockTicking)
            && (-1..=1).all(|x| (-1..=1).all(|z| state.entities_loaded((x, z))))
    }

    fn bottom_vehicle(&self, mut j: usize) -> usize {
        while let Some(v) = self.entities[j].vehicle.and_then(|u| self.index_of(u)) {
            j = v;
        }
        j
    }

    /// Players run even past the simulation distance.
    pub(crate) fn entity_runs(&self, i: usize) -> bool {
        !self.chunks.on || self.is_player(i) || self.chunks.in_entity_ticking_range(chunk_at(self.entities[i].pos))
    }

    pub(crate) fn entity_out_of_place(&self, i: usize) -> bool {
        let c = chunk_at(self.entities[i].pos);
        self.chunks.on && self.chunks.state.borrow().visibility(c) != Visibility::Ticking
    }

    /// Players are always there, and a vehicle takes its riders along.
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
        let one_list = self.chunks.system == ChunkSystem::Moonrise;
        // Entities that arrived by themselves come after the chunks that changed, in the order they
        // arrived.
        new.sort_by_key(|&(since, section, arrived, _)| {
            // Moonrise goes through a chunk's entities in one list.
            let by_section = if since == u64::MAX || one_list { (0, 0, 0) } else { (section.1, section.0, section.2) };
            (since, by_section, arrived)
        });
        self.chunks.seen = seen;
        self.chunks.tick_list.retain(|u| ticking.contains(u));
        self.chunks.tick_list.extend(new.into_iter().map(|n| n.3));
        if !hide.is_empty() {
            for e in self.entities.take_if(|e| hide.contains_key(&e.uid)) {
                self.chunks.hidden.entry(hide[&e.uid]).or_default().push(e);
            }
        }
    }

    /// With `hurry` nothing waits for its load delay.
    pub(crate) fn tick_entity_manager(&mut self, hurry: bool) {
        if !self.chunks.on || self.chunks.system == ChunkSystem::Moonrise {
            return;
        }
        let left = self.enter(crate::causes::UNKNOWN);
        for c in self.chunks.state.get_mut().arrived(hurry) {
            for tag in self.chunks.saved.remove(&c).unwrap_or_default() {
                self.load_entity(&tag, None);
            }
            self.chunks.state.get_mut().entity_loads.insert(c, EntityLoad::Loaded);
        }
        self.leave(left);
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
                // What was saved is read before anything is added to it.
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

    fn store_entities(&mut self, c: Chunk) {
        self.chunks.hold(c);
        let from = self.entities.len();
        let group = self.chunks.hidden.remove(&c).unwrap_or_default();
        self.entities.extend(group);
        let (mut tags, mut kept) = (Vec::new(), Vec::new());
        for j in from..self.entities.len() {
            let id = self.entity_type_id(j);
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
        let left: Vec<Entity> = self.entities.split_off(from).into_iter().filter(|e| kept.contains(&e.uid)).collect();
        if !left.is_empty() {
            self.chunks.hidden.insert(c, left);
        }
        if !tags.is_empty() {
            self.chunks.saved.entry(c).or_default().extend(tags);
        }
        self.chunks.last.set([None; 4]);
    }

    /// Until [`Sim::reopen_chunks`] everything can be reached. Loaded chunks that are not marked go
    /// back to what was saved last.
    pub(crate) fn close_chunks(&mut self) {
        let chunks = &mut self.chunks;
        chunks.reopens = std::mem::replace(&mut chunks.on, false);
        chunks.last.set([None; 4]);
        let mut files = std::mem::take(&mut chunks.files);
        let old = if chunks.reopens { chunks.state.get_mut().unmarked() } else { Vec::new() };
        chunks.tick_list.clear();
        chunks.seen = 0;
        chunks.players.clear();
        chunks.pearls.clear();
        chunks.pearl_chunks.clear();
        chunks.empty_time = 0;
        self.entities.extend(std::mem::take(&mut chunks.hidden).into_values().flatten());
        for c in old {
            if let Some(file) = files.remove(&c).filter(|_| !self.ticks_unsaved(c)) {
                let now = self.pack_chunk(c);
                self.note_reverted(&now, &file);
                self.read_chunk(c, file);
            }
        }
        if self.chunks.reopens {
            self.ticks.unload_all(self.time);
            self.fluid_ticks.unload_all(self.time);
        }
    }

    pub(crate) fn reopen_chunks(&mut self) {
        self.chunks.on = std::mem::take(&mut self.chunks.reopens);
        self.chunks.state.get_mut().reopen(self.chunks.on);
        // A player's pearls take their tickets again, as in `ServerPlayer.loadAndSpawnEnderPearl`.
        for i in 0..self.entities.len() {
            let e = &self.entities[i];
            let pearl = matches!(e.kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. });
            let at = chunk_at(e.pos);
            if pearl && self.owned_by_player(i) {
                self.add_ticket_with_radius(TicketType::EnderPearl, at, 2);
            }
        }
        if !self.chunks.on {
            return;
        }
        for p in self.bes.ticking() {
            self.bes.stop(p);
        }
        self.settle_chunks_in(true);
        for c in self.chunks.hidden.keys().copied().collect::<Vec<_>>() {
            self.store_entities(c);
        }
        self.tick_entity_manager(true);
    }

    pub fn unloaded_entities(&self) -> usize {
        self.chunks.hidden.values().map(Vec::len).sum::<usize>()
            + self.chunks.saved.values().map(Vec::len).sum::<usize>()
    }
}
