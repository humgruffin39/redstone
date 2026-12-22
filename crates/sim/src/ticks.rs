//! Scheduled block ticks, drained in the game's order. Mirrors `LevelTicks` and `LevelChunkTicks`.

use crate::world::{Fx, FxMap};
use rdk_core::Pos;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};
use std::hash::BuildHasherDefault;

/// `TickPriority`, ordered as the game compares it: extremely high first.
pub mod priority {
    pub const EXTREMELY_HIGH: i8 = -3;
    pub const VERY_HIGH: i8 = -2;
    pub const HIGH: i8 = -1;
    pub const NORMAL: i8 = 0;
}

/// One scheduled tick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tick {
    pub pos: Pos,
    pub block: u32,
    pub trigger: u64,
    pub priority: i8,
    pub sub: i64,
    /// The step that scheduled it and how that step reached the block, when causes are traced.
    pub cause: crate::causes::Ctx,
}

/// The last part tells ticks apart that a copied area gave the same order.
type Key = (u64, i8, i64, u64);

/// The ticks of one chunk column, in `ScheduledTick.DRAIN_ORDER`.
#[derive(Clone, Default)]
struct Container {
    queue: BTreeMap<Key, (Pos, u32, crate::causes::Ctx)>,
    set: HashSet<(Pos, u32), BuildHasherDefault<Fx>>,
    /// `pendingTicks`: those saved with the chunk, which are counted from when it next ticks.
    pending: Vec<SavedTick>,
}

/// `SavedTick`.
#[derive(Clone, Copy)]
struct SavedTick {
    pos: Pos,
    block: u32,
    delay: i64,
    priority: i8,
    cause: crate::causes::Ctx,
}

impl Container {
    fn peek(&self) -> Option<Tick> {
        self.queue.iter().next().map(|(&(trigger, priority, sub, _), &(pos, block, cause))| Tick {
            pos,
            block,
            trigger,
            priority,
            sub,
            cause,
        })
    }

    fn poll(&mut self) -> Option<Tick> {
        let t = self.peek()?;
        self.queue.pop_first();
        self.set.remove(&(t.pos, t.block));
        Some(t)
    }
}

/// The game's limit on ticks run per game tick.
const MAX_PER_TICK: usize = 65536;

/// Order of ticks due in the same game tick: priority, then the order they were scheduled.
type Intra = (i8, i64);
type ChunkKey = (i32, i32);

#[derive(Clone, Default)]
pub struct Ticks {
    chunks: FxMap<(i32, i32), Container>,
    /// Ticks collected for this game tick and not yet run, as `toRunThisTick`.
    pub due: std::collections::VecDeque<Tick>,
    due_set: HashSet<(Pos, u32), BuildHasherDefault<Fx>>,
    /// `alreadyRunThisTick`.
    ran: Vec<Tick>,
    /// How many ticks were ever scheduled.
    scheduled: u64,
}

fn chunk(p: Pos) -> (i32, i32) {
    (p.x >> 4, p.z >> 4)
}

impl Ticks {
    /// Adds a tick unless the same block already has one waiting at that position.
    pub fn schedule(&mut self, t: Tick) {
        let c = self.chunks.entry(chunk(t.pos)).or_default();
        if c.set.insert((t.pos, t.block)) {
            self.scheduled += 1;
            c.queue.insert((t.trigger, t.priority, t.sub, self.scheduled), (t.pos, t.block, t.cause));
        }
    }

    /// The ticks of the box from `min` to `max`, those already run in this game tick too, for
    /// [`copy_from`](Self::copy_from).
    pub fn in_area(&self, min: Pos, max: Pos) -> Vec<Tick> {
        let inside = |p: Pos| {
            (min.x..=max.x).contains(&p.x) && (min.y..=max.y).contains(&p.y) && (min.z..=max.z).contains(&p.z)
        };
        let mut found: Vec<Tick> = self.ran.iter().chain(&self.due).copied().collect();
        found.extend(self.all());
        found.retain(|t| inside(t.pos));
        found
    }

    /// `copyAreaFrom`: the ticks `found` in an area of a level again at `offset`, after every one
    /// of them.
    pub fn copy_from(&mut self, found: Vec<Tick>, offset: Pos) {
        let subs = || found.iter().map(|t| t.sub);
        let (Some(least), Some(most)) = (subs().min(), subs().max()) else { return };
        for t in found {
            self.schedule(Tick { pos: t.pos + offset, sub: t.sub - least + most + 1, ..t });
        }
    }

    /// `hasScheduledTick`: a tick is waiting that has not been collected for running.
    pub fn has(&self, pos: Pos, block: u32) -> bool {
        self.chunks.get(&chunk(pos)).is_some_and(|c| c.set.contains(&(pos, block)))
    }

    /// `willTickThisTick`: collected for this game tick and not yet run.
    pub fn will_tick_this_tick(&self, pos: Pos, block: u32) -> bool {
        self.due_set.contains(&(pos, block))
    }

    /// Collects the ticks due at `now` in the chunks that `runs` lets, merging chunks as
    /// `LevelTicks.collectTicks` does.
    pub fn collect(&mut self, now: u64, runs: impl Fn((i32, i32)) -> bool) {
        let intra = |t: &Tick| (t.priority, t.sub);
        let mut heap: BinaryHeap<Reverse<(Intra, ChunkKey)>> = BinaryHeap::new();
        for (&k, c) in &self.chunks {
            if let Some(t) = c.peek().filter(|t| t.trigger <= now && runs(k)) {
                heap.push(Reverse((intra(&t), k)));
            }
        }
        while self.due.len() < MAX_PER_TICK {
            let Some(Reverse((_, k))) = heap.pop() else { break };
            let next_best = heap.peek().map(|Reverse((o, _))| *o);
            let c = self.chunks.get_mut(&k).expect("chunk with ticks");
            let t = c.poll().expect("peeked tick");
            self.due.push_back(t);
            while self.due.len() < MAX_PER_TICK {
                match c.peek() {
                    Some(n) if n.trigger <= now && next_best.is_none_or(|o| intra(&n) <= o) => {
                        c.poll();
                        self.due.push_back(n);
                    }
                    _ => break,
                }
            }
            if let Some(n) = c.peek().filter(|n| n.trigger <= now)
                && self.due.len() < MAX_PER_TICK
            {
                heap.push(Reverse((intra(&n), k)));
            }
        }
        self.due_set = self.due.iter().map(|t| (t.pos, t.block)).collect();
    }

    /// Takes the next collected tick to run.
    pub fn next_due(&mut self) -> Option<Tick> {
        let t = self.due.pop_front()?;
        self.due_set.remove(&(t.pos, t.block));
        self.ran.push(t);
        Some(t)
    }

    pub fn finish(&mut self) {
        self.due.clear();
        self.due_set.clear();
        self.ran.clear();
        self.chunks.retain(|_, c| !c.set.is_empty());
    }

    /// `LevelChunkTicks.pack`: chunk `c` is saved at `now`, its ticks by how long they have left.
    pub(crate) fn unload(&mut self, c: (i32, i32), now: u64) {
        let Some(c) = self.chunks.get_mut(&c) else { return };
        let mut ticks: Vec<_> = std::mem::take(&mut c.queue).into_iter().collect();
        ticks.sort_by_key(|(k, _)| (k.2, k.3));
        c.pending.extend(ticks.into_iter().map(|((trigger, priority, ..), (pos, block, cause))| SavedTick {
            pos,
            block,
            delay: trigger as i64 - now as i64,
            priority,
            cause,
        }));
    }

    /// [`Ticks::unload`] for every chunk.
    pub(crate) fn unload_all(&mut self, now: u64) {
        for c in self.chunks.keys().copied().collect::<Vec<_>>() {
            self.unload(c, now);
        }
    }

    /// `LevelChunkTicks.unpack`: the saved ticks of chunk `c` start at `now`, before any other in
    /// their order.
    pub(crate) fn unpack(&mut self, c: (i32, i32), now: u64) {
        let Some(c) = self.chunks.get_mut(&c) else { return };
        let saved = std::mem::take(&mut c.pending);
        let first = -(saved.len() as i64);
        for (sub, t) in (first..).zip(saved) {
            self.scheduled += 1;
            let trigger = (now as i64 + t.delay).max(0) as u64;
            c.queue.insert((trigger, t.priority, sub, self.scheduled), (t.pos, t.block, t.cause));
        }
    }

    /// The most ticks waiting in one chunk.
    pub(crate) fn most_in_a_chunk(&self) -> usize {
        self.chunks.values().map(|c| c.queue.len()).max().unwrap_or(0)
    }

    /// `LevelChunkTicks.pack` and `unpack`: each chunk's ticks again, `later` ticks on, numbered
    /// in the order they were scheduled so that the last comes just before `base`.
    pub(crate) fn reload(&mut self, base: i64, later: u64) {
        for c in self.chunks.values_mut() {
            let mut all: Vec<_> = std::mem::take(&mut c.queue).into_iter().collect();
            all.sort_by_key(|((_, _, sub, n), _)| (*sub, *n));
            let first = base - all.len() as i64;
            for (i, ((trigger, priority, _, n), t)) in all.into_iter().enumerate() {
                c.queue.insert((trigger + later, priority, first + i as i64, n), t);
            }
        }
    }

    /// Every waiting tick, in drain order.
    pub fn all(&self) -> Vec<Tick> {
        let mut v: Vec<Tick> = self
            .chunks
            .values()
            .flat_map(|c| {
                c.queue.iter().map(|(&(trigger, priority, sub, _), &(pos, block, cause))| Tick {
                    pos,
                    block,
                    trigger,
                    priority,
                    sub,
                    cause,
                })
            })
            .collect();
        v.sort_by_key(|t| (t.trigger, t.priority, t.sub));
        v
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.values().all(|c| c.queue.is_empty())
    }
}
