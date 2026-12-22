//! Block storage, block entities and their tickers.

use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

/// A small fast hasher for positions and ids; the maps never see untrusted keys.
#[derive(Default)]
pub struct Fx(u64);

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }

    fn write_i32(&mut self, n: i32) {
        self.write_u64(n as u32 as u64);
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}

pub type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

/// `Level.isInSpawnableBounds`: within 20 000 000 up and down and the world's border lines.
pub fn in_spawnable_bounds(p: Pos) -> bool {
    (-20_000_000..20_000_000).contains(&p.y) && (-30_000_000..30_000_000).contains(&p.x) && (-30_000_000..30_000_000).contains(&p.z)
}

/// Blocks in 16-cube sections; everything not stored is air.
pub struct Blocks {
    /// Shared with copies of the world until one of them writes, so a copy costs little.
    sections: FxMap<(i32, i32, i32), Arc<[StateId; 4096]>>,
    air: StateId,
    void_air: StateId,
    /// The dimension's build limits.
    min_y: i32,
    max_y: i32,
    /// Whether each state ticks at random, and how many such blocks each section holds
    /// (`LevelChunkSection.tickingBlockCount`).
    random_ticks: std::sync::Arc<[bool]>,
    ticking: FxMap<(i32, i32, i32), u16>,
    /// Every change as position, old state and new state, while the light engines want them.
    /// In cells, so the light engines can take it while the world is only read.
    log: std::cell::RefCell<Vec<(Pos, StateId, StateId)>>,
    logging: std::cell::Cell<bool>,
}

impl Blocks {
    pub fn new(air: StateId, void_air: StateId, random_ticks: std::sync::Arc<[bool]>, kind: &crate::DimensionType) -> Blocks {
        Blocks {
            sections: FxMap::default(),
            air,
            void_air,
            min_y: kind.min_y,
            max_y: kind.max_y(),
            random_ticks,
            ticking: FxMap::default(),
            log: Default::default(),
            logging: Default::default(),
        }
    }

    /// `LevelHeightAccessor.getMinY`: the lowest block.
    pub fn min_y(&self) -> i32 {
        self.min_y
    }

    /// `LevelHeightAccessor.getMaxY`: the highest block.
    pub fn max_y(&self) -> i32 {
        self.max_y
    }

    /// Whether the dimension has a block at `p`.
    pub fn in_bounds(&self, p: Pos) -> bool {
        (self.min_y..=self.max_y).contains(&p.y) && p.x.abs() < 30_000_000 && p.z.abs() < 30_000_000
    }

    /// The chunks holding any stored section, by chunk coordinates.
    pub fn chunks(&self) -> Vec<(i32, i32)> {
        let mut out: Vec<_> = self.sections.keys().map(|&(x, _, z)| (x, z)).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The sections holding a block that ticks at random, by section coordinates.
    pub fn ticking_sections(&self) -> Vec<(i32, i32, i32)> {
        let mut out: Vec<_> = self.ticking.iter().filter(|(_, n)| **n > 0).map(|(k, _)| *k).collect();
        out.sort_unstable();
        out
    }

    /// Whether the section at `k` holds a block that ticks at random
    /// (`LevelChunkSection.isRandomlyTicking`).
    pub(crate) fn section_ticking(&self, k: (i32, i32, i32)) -> bool {
        self.ticking.get(&k).is_some_and(|n| *n > 0)
    }

    /// Whether the section at `k` (section coordinates) is stored; one that is not is all air.
    pub(crate) fn section_stored(&self, k: (i32, i32, i32)) -> bool {
        self.sections.contains_key(&k)
    }

    /// Starts or stops logging changes for [`take_log`](Self::take_log).
    pub(crate) fn set_logging(&self, on: bool) {
        self.logging.set(on);
        self.log.borrow_mut().clear();
    }

    /// The changes since the last call, oldest first.
    pub(crate) fn take_log(&self) -> Vec<(Pos, StateId, StateId)> {
        self.log.take()
    }

    pub(crate) fn log_len(&self) -> usize {
        self.log.borrow().len()
    }

    fn key(p: Pos) -> ((i32, i32, i32), usize) {
        ((p.x >> 4, p.y >> 4, p.z >> 4), (((p.y & 15) << 8) | ((p.z & 15) << 4) | (p.x & 15)) as usize)
    }

    pub fn get(&self, p: Pos) -> StateId {
        if !self.in_bounds(p) {
            return self.void_air;
        }
        let (k, i) = Self::key(p);
        self.sections.get(&k).map_or(self.air, |s| s[i])
    }

    /// Stores a state and returns the one it replaced.
    pub fn set(&mut self, p: Pos, s: StateId) -> StateId {
        let (k, i) = Self::key(p);
        let air = self.air;
        if s == air && !self.sections.contains_key(&k) {
            return air;
        }
        let sec = self.sections.entry(k).or_insert_with(|| Arc::new([air; 4096]));
        let old = std::mem::replace(&mut Arc::make_mut(sec)[i], s);
        let (was, now) = (self.random_ticks[old as usize], self.random_ticks[s as usize]);
        if was != now {
            let n = self.ticking.entry(k).or_insert(0);
            if now { *n += 1 } else { *n -= 1 }
        }
        if self.logging.get() && old != s {
            self.log.get_mut().push((p, old, s));
        }
        old
    }

    /// Every stored non-air block.
    pub fn iter(&self) -> impl Iterator<Item = (Pos, StateId)> + '_ {
        let air = self.air;
        self.sections.iter().flat_map(move |(&(sx, sy, sz), sec)| {
            sec.iter().enumerate().filter(move |(_, s)| **s != air).map(move |(i, &s)| {
                let i = i as i32;
                (Pos::new(sx * 16 + (i & 15), sy * 16 + (i >> 8), sz * 16 + ((i >> 4) & 15)), s)
            })
        })
    }
}

impl Clone for Blocks {
    fn clone(&self) -> Self {
        Blocks {
            sections: self.sections.clone(),
            air: self.air,
            void_air: self.void_air,
            min_y: self.min_y,
            max_y: self.max_y,
            random_ticks: self.random_ticks.clone(),
            ticking: self.ticking.clone(),
            log: self.log.clone(),
            logging: self.logging.clone(),
        }
    }
}

/// A block moving with a piston, as `PistonMovingBlockEntity`.
#[derive(Clone, Debug)]
pub struct Moving {
    pub moved: StateId,
    pub dir: Dir,
    pub extending: bool,
    pub source: bool,
    pub progress: f32,
    pub progress_o: f32,
    pub last_ticked: u64,
}

impl Moving {
    pub fn push_dir(&self) -> Dir {
        if self.extending { self.dir } else { self.dir.opposite() }
    }
}

/// One stack in a container: item id, count, the item's stack limit and its components in text
/// form, which must match for two stacks to merge.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub item: String,
    pub count: u32,
    pub max: u32,
    pub components: Option<String>,
}

impl Stack {
    /// `ItemStack.isSameItemSameComponents`.
    pub fn same_kind(&self, o: &Stack) -> bool {
        self.item == o.item && self.components == o.components
    }
}

/// A container block entity's slots and the state the game keeps beside them.
#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub items: Vec<Option<Stack>>,
    /// A hopper's `TransferCooldown`.
    pub cooldown: i32,
    /// The game time a hopper last ticked.
    pub ticked: u64,
    /// A crafter's disabled slots, as bits.
    pub disabled: u16,
    /// A crafter's `crafting_ticks_remaining`.
    pub crafting_ticks: i32,
    /// A brewing stand's state beside its slots.
    pub brew: Brew,
    /// A furnace's state beside its slots.
    pub cook: crate::cook::Cook,
}

/// `BrewingStandBlockEntity`'s fields beside its slots.
#[derive(Clone, Debug, Default)]
pub struct Brew {
    /// `brewTime`: ticks left of the brew under way, or 0.
    pub time: i32,
    /// `totalBrewTime`: what `time` began at.
    pub total_time: i32,
    /// `fuel`: brews left before more fuel is taken.
    pub fuel: i32,
    /// `totalFuel`: what `fuel` began at.
    pub total_fuel: i32,
    /// `speedMultiplier`.
    pub speed: f32,
    /// `ingredient`: the ingredient the brew under way started with.
    pub ingredient: Option<String>,
    /// `lastPotionCount`: which bottle slots were full when the block last showed them.
    pub shown: Option<[bool; 3]>,
}

impl Inventory {
    pub fn new(size: usize) -> Inventory {
        Inventory { items: vec![None; size], cooldown: -1, ..Default::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.items.iter().all(Option::is_none)
    }
}

#[derive(Clone, Debug)]
pub enum Data {
    Comparator { output: i32 },
    Moving(Moving),
    Container(Inventory),
    /// `TheEndGatewayBlockEntity.teleportCooldown`, which the game does not save; its age is in
    /// the tag.
    Gateway { cooldown: i32 },
    /// A sculk sensor's or shrieker's vibrations.
    Listener(Box<crate::vibration::Listening>),
    Other,
}

/// A block entity, with the tag it was set from so it can be read back unchanged.
#[derive(Clone, Debug)]
pub struct BlockEntity {
    pub uid: u64,
    pub data: Data,
    pub nbt: Option<rdk_core::nbt::Nbt>,
    /// The step that made it and how that step reached the block, when causes are traced.
    pub cause: crate::causes::Ctx,
    /// The entry of its `SpawnPotentials` a spawner drew its `SpawnData` from, and what it drew:
    /// in the game the two are one object until the block entity is loaded again.
    pub(crate) drawn_spawn: Option<(usize, rdk_core::nbt::Nbt)>,
}

/// Block entities and the order the game ticks them in, as `Level.blockEntityTickers`.
#[derive(Clone, Default)]
pub struct Entities {
    pub map: FxMap<Pos, BlockEntity>,
    next_uid: u64,
    /// Ticker wrappers in game order; each points at the block entity it currently ticks.
    tickers: Vec<Option<(Pos, u64)>>,
    pending: Vec<Option<(Pos, u64)>>,
    ticking: bool,
    /// Which wrapper serves each position, as `LevelChunk.tickersInLevel`.
    wrappers: FxMap<Pos, (bool, usize)>,
    /// The block entities that listen for vibrations, as the chunks' game event listener
    /// registries hold them.
    pub listeners: std::collections::BTreeSet<Pos>,
    /// Each chunk's `blockEntities` map, as the positions it walks in order.
    chunk_order: FxMap<(i32, i32), crate::pos_table::PosTable>,
}

impl Entities {
    pub fn get(&self, p: Pos) -> Option<&BlockEntity> {
        self.map.get(&p)
    }

    pub fn get_mut(&mut self, p: Pos) -> Option<&mut BlockEntity> {
        self.map.get_mut(&p)
    }

    /// The block entities of chunk (`cx`, `cz`) in the order `LevelChunk.getBlockEntities()`
    /// walks them.
    pub(crate) fn in_chunk(&self, cx: i32, cz: i32) -> Vec<Pos> {
        self.chunk_order.get(&(cx, cz)).map_or_else(Vec::new, |c| c.list())
    }

    pub fn moving(&self, p: Pos) -> Option<&Moving> {
        match self.map.get(&p).map(|b| &b.data) {
            Some(Data::Moving(m)) => Some(m),
            _ => None,
        }
    }

    /// Adds a block entity, as `LevelChunk.addAndRegisterBlockEntity`; `ticks` says whether it has a ticker.
    pub fn add(&mut self, p: Pos, data: Data, nbt: Option<rdk_core::nbt::Nbt>, ticks: bool) {
        self.next_uid += 1;
        let uid = self.next_uid;
        if matches!(data, Data::Listener(_)) {
            self.listeners.insert(p);
        } else {
            self.listeners.remove(&p);
        }
        self.map.insert(p, BlockEntity { uid, data, nbt, cause: (None, crate::causes::Via::Action), drawn_spawn: None });
        self.chunk_order.entry((p.x >> 4, p.z >> 4)).or_default().add(p);
        if ticks {
            self.start(p);
        } else {
            self.remove_ticker(p);
        }
    }

    /// None, with ids that go on from here.
    pub(crate) fn emptied(&self) -> Entities {
        Entities { next_uid: self.next_uid, ..Entities::default() }
    }

    /// Takes the block entity at `p` off the tickers.
    pub(crate) fn stop(&mut self, p: Pos) {
        self.remove_ticker(p);
    }

    /// `LevelChunk.updateBlockEntityTicker`: the block entity at `p` ticks from now on, after
    /// all others unless one did there.
    pub(crate) fn start(&mut self, p: Pos) {
        let Some(uid) = self.map.get(&p).map(|b| b.uid) else { return };
        match self.wrappers.get(&p) {
            Some(&(pending, i)) => {
                let list = if pending { &mut self.pending } else { &mut self.tickers };
                list[i] = Some((p, uid));
            }
            None => {
                let pending = self.ticking;
                let list = if pending { &mut self.pending } else { &mut self.tickers };
                list.push(Some((p, uid)));
                self.wrappers.insert(p, (pending, list.len() - 1));
            }
        }
    }

    /// Removes a block entity and its ticker, as `LevelChunk.removeBlockEntity`.
    pub fn remove(&mut self, p: Pos) -> Option<BlockEntity> {
        let be = self.map.remove(&p);
        if let Some(c) = self.chunk_order.get_mut(&(p.x >> 4, p.z >> 4)) {
            c.remove(p);
        }
        self.listeners.remove(&p);
        self.remove_ticker(p);
        be
    }

    fn remove_ticker(&mut self, p: Pos) {
        if let Some((pending, i)) = self.wrappers.remove(&p) {
            let list = if pending { &mut self.pending } else { &mut self.tickers };
            list[i] = None;
        }
    }

    /// Starts the block entity phase and returns how many tickers to visit.
    pub fn begin(&mut self) -> usize {
        self.ticking = true;
        if !self.pending.is_empty() {
            let base = self.tickers.len();
            for (i, t) in self.pending.drain(..).enumerate() {
                if let Some((p, _)) = t
                    && let Some(w) = self.wrappers.get_mut(&p)
                {
                    *w = (false, base + i);
                }
                self.tickers.push(t);
            }
        }
        self.tickers.len()
    }

    /// The live ticker at `i`, if its block entity still exists.
    pub fn ticker(&self, i: usize) -> Option<Pos> {
        let (p, uid) = self.tickers.get(i).copied().flatten()?;
        (self.map.get(&p).map(|b| b.uid) == Some(uid)).then_some(p)
    }

    /// Ends the phase, dropping removed tickers while keeping the order of the rest.
    pub fn end(&mut self) {
        let map = &self.map;
        let mut kept = Vec::with_capacity(self.tickers.len());
        for t in self.tickers.drain(..) {
            if let Some((p, uid)) = t
                && map.get(&p).map(|b| b.uid) == Some(uid)
            {
                kept.push(t);
            }
        }
        self.tickers = kept;
        self.wrappers.retain(|_, (pending, _)| *pending);
        for (i, t) in self.tickers.iter().enumerate() {
            if let Some((p, _)) = t {
                self.wrappers.insert(*p, (false, i));
            }
        }
        self.ticking = false;
    }

    /// Positions of ticking block entities, in tick order.
    pub fn ticking(&self) -> Vec<Pos> {
        self.tickers.iter().chain(&self.pending).filter_map(|t| t.map(|(p, _)| p)).collect()
    }
}
