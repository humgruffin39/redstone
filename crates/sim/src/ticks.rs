//! Scheduled block ticks, drained in the game's order. Mirrors `LevelTicks` and `LevelChunkTicks`.

use crate::chunks::table::Table;
use crate::world::{Fx, FxMap};
use rdk_core::Pos;
use std::collections::{BTreeMap, HashSet};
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
pub(crate) struct SavedTick {
    pub(crate) pos: Pos,
    pub(crate) block: u32,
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

#[derive(Clone)]
pub struct Ticks {
    chunks: FxMap<(i32, i32), Container>,
    /// `nextTickForContainer`. Ticks of two chunks with the same priority and order, as chunks that
    /// were loaded have, run in the order this lists the chunks in.
    next: Table<u64>,
    /// No time in `next` is before this one.
    soonest: u64,
    /// Ticks collected for this game tick and not yet run, as `toRunThisTick`.
    pub due: std::collections::VecDeque<Tick>,
    due_set: HashSet<(Pos, u32), BuildHasherDefault<Fx>>,
    /// `alreadyRunThisTick`.
    ran: Vec<Tick>,
    /// How many ticks were ever scheduled.
    scheduled: u64,
    /// `LevelChunkTicksMixin.dirty` of Moonrise, where that is kept: the chunks whose ticks changed
    /// since they were saved.
    dirty: Option<HashSet<(i32, i32), BuildHasherDefault<Fx>>>,
}

impl Default for Ticks {
    fn default() -> Ticks {
        Ticks {
            chunks: FxMap::default(),
            next: Table::new(16),
            soonest: u64::MAX,
            due: Default::default(),
            due_set: HashSet::default(),
            ran: Vec::new(),
            scheduled: 0,
            dirty: None,
        }
    }
}

/// `containersToTick`: a `PriorityQueue` of chunks by their first tick, whose order among equals
/// is that of its heap.
#[derive(Default)]
struct ToTick(Vec<(Intra, (i32, i32))>);

impl ToTick {
    /// `PriorityQueue.siftUp`.
    fn add(&mut self, e: (Intra, (i32, i32))) {
        let mut k = self.0.len();
        self.0.push(e);
        while k > 0 {
            let parent = (k - 1) / 2;
            if e.0 >= self.0[parent].0 {
                break;
            }
            self.0.swap(k, parent);
            k = parent;
        }
    }

    /// `PriorityQueue.poll`, with `siftDown`.
    fn poll(&mut self) -> Option<(i32, i32)> {
        let last = self.0.pop()?;
        let Some(first) = self.0.first_mut() else { return Some(last.1) };
        let top = std::mem::replace(first, last);
        let (mut k, n) = (0, self.0.len());
        while k < n / 2 {
            let mut child = 2 * k + 1;
            if child + 1 < n && self.0[child].0 > self.0[child + 1].0 {
                child += 1;
            }
            if self.0[k].0 <= self.0[child].0 {
                break;
            }
            self.0.swap(k, child);
            k = child;
        }
        Some(top.1)
    }
}

fn chunk(p: Pos) -> (i32, i32) {
    (p.x >> 4, p.z >> 4)
}

impl Ticks {
    /// Keeps which chunks' ticks change, for [`Ticks::unsaved`].
    pub(crate) fn keep_changes(&mut self) {
        self.dirty = Some(HashSet::default());
    }

    /// `LevelChunkTicksMixin.moonrise$isDirty`: whether chunk `c` is to be saved for its ticks. One
    /// that was saved in this very tick is counted too, as what is saved again is the same.
    pub(crate) fn unsaved(&self, c: (i32, i32)) -> bool {
        self.dirty.as_ref().is_some_and(|d| d.contains(&c)) || self.chunks.get(&c).is_some_and(|c| !c.queue.is_empty())
    }

    /// Chunk `c` was saved or read.
    pub(crate) fn saved(&mut self, c: (i32, i32)) {
        self.dirty.iter_mut().for_each(|d| _ = d.remove(&c));
    }

    /// Adds a tick unless the same block already has one waiting at that position.
    pub fn schedule(&mut self, t: Tick) {
        let c = self.chunks.entry(chunk(t.pos)).or_default();
        if c.set.insert((t.pos, t.block)) {
            self.dirty.iter_mut().for_each(|d| _ = d.insert(chunk(t.pos)));
            self.scheduled += 1;
            let key = (t.trigger, t.priority, t.sub, self.scheduled);
            c.queue.insert(key, (t.pos, t.block, t.cause));
            // `chunkScheduleUpdater`.
            if c.queue.first_key_value().is_some_and(|(k, _)| *k == key) {
                self.next.insert(chunk(t.pos), t.trigger);
                self.soonest = self.soonest.min(t.trigger);
            }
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
        if self.soonest > now {
            return;
        }
        let intra = |t: &Tick| (t.priority, t.sub);
        let mut heap = ToTick::default();
        let chunks = &mut self.chunks;
        // `sortContainersToTick`.
        self.next.retain(|k, next| {
            if *next > now {
                return true;
            }
            let Some(t) = chunks.get(&k).and_then(Container::peek) else { return false };
            if t.trigger > now {
                *next = t.trigger;
            } else if runs(k) {
                heap.add((intra(&t), k));
                return false;
            }
            true
        });
        // `drainContainers`.
        while self.due.len() < MAX_PER_TICK {
            let Some(k) = heap.poll() else { break };
            let next_best = heap.0.first().map(|(o, _)| *o);
            self.dirty.iter_mut().for_each(|d| _ = d.insert(k));
            let c = chunks.get_mut(&k).expect("chunk with ticks");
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
            if let Some(n) = c.peek() {
                if n.trigger <= now && self.due.len() < MAX_PER_TICK {
                    heap.add((intra(&n), k));
                } else {
                    self.next.insert(k, n.trigger);
                }
            }
        }
        // `rescheduleLeftoverContainers`.
        for (_, k) in heap.0 {
            if let Some(t) = chunks.get(&k).and_then(Container::peek) {
                self.next.insert(k, t.trigger);
            }
        }
        self.soonest = self.next.iter().map(|(_, t)| *t).min().unwrap_or(u64::MAX);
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

    /// `LevelChunkTicks.pack`: the ticks of chunk `c` as they are saved at `now`, by how long they
    /// have left.
    pub(crate) fn pack(&self, c: (i32, i32), now: u64) -> Vec<SavedTick> {
        let Some(c) = self.chunks.get(&c) else { return Vec::new() };
        let mut ticks: Vec<_> = c.queue.iter().collect();
        ticks.sort_by_key(|(k, _)| (k.2, k.3));
        let left = ticks.into_iter().map(|(&(trigger, priority, ..), &(pos, block, cause))| SavedTick {
            pos,
            block,
            delay: trigger as i64 - now as i64,
            priority,
            cause,
        });
        c.pending.iter().copied().chain(left).collect()
    }

    /// Chunk `c` is read again with the ticks `saved`, which wait for [`Ticks::unpack`].
    pub(crate) fn read(&mut self, c: (i32, i32), saved: Vec<SavedTick>) {
        self.next.remove(c);
        self.saved(c);
        if saved.is_empty() {
            self.chunks.remove(&c);
            return;
        }
        let set = saved.iter().map(|t| (t.pos, t.block)).collect();
        self.chunks.insert(c, Container { queue: BTreeMap::new(), set, pending: saved });
    }

    /// Every chunk is saved at `now` and read again.
    pub(crate) fn unload_all(&mut self, now: u64) {
        for c in self.chunks.keys().copied().collect::<Vec<_>>() {
            let saved = self.pack(c, now);
            self.read(c, saved);
        }
    }

    /// `LevelChunkTicks.unpack`: the saved ticks of chunk `c` start at `now`, before any other in
    /// their order.
    pub(crate) fn unpack(&mut self, c: (i32, i32), now: u64) {
        let at = c;
        let Some(c) = self.chunks.get_mut(&c) else { return };
        let saved = std::mem::take(&mut c.pending);
        let first = -(saved.len() as i64);
        for (sub, t) in (first..).zip(saved) {
            self.scheduled += 1;
            let trigger = (now as i64 + t.delay).max(0) as u64;
            let key = (trigger, t.priority, sub, self.scheduled);
            c.queue.insert(key, (t.pos, t.block, t.cause));
            if c.queue.first_key_value().is_some_and(|(k, _)| *k == key) {
                self.next.insert(at, trigger);
                self.soonest = self.soonest.min(trigger);
            }
        }
    }

    /// The most ticks waiting in one chunk.
    pub(crate) fn most_in_a_chunk(&self) -> usize {
        self.chunks.values().map(|c| c.queue.len()).max().unwrap_or(0)
    }

    /// `LevelChunkTicks.pack` and `unpack`: each chunk's ticks again, `later` ticks on, numbered
    /// in the order they were scheduled so that the last comes just before `base`. The chunks come
    /// back in `order`.
    pub(crate) fn reload(&mut self, base: i64, later: u64, order: &[(i32, i32)]) {
        self.next = Table::new(16);
        for k in order {
            let Some(c) = self.chunks.get_mut(k) else { continue };
            let mut all: Vec<_> = std::mem::take(&mut c.queue).into_iter().collect();
            all.sort_by_key(|((_, _, sub, n), _)| (*sub, *n));
            let first = base - all.len() as i64;
            for (i, ((trigger, priority, _, n), t)) in all.into_iter().enumerate() {
                c.queue.insert((trigger + later, priority, first + i as i64, n), t);
            }
            if let Some(t) = c.peek() {
                self.next.insert(*k, t.trigger);
                self.soonest = self.soonest.min(t.trigger);
            }
        }
    }

    /// The chunks that hold ticks.
    pub(crate) fn places(&self) -> impl Iterator<Item = (i32, i32)> {
        self.chunks.keys().copied()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_that_tie_between_chunks_run_in_the_game_s_order() {
        let text = include_str!("../tests/data/tick_order.txt");
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let (mut ticks, mut now, mut id) = (Ticks::default(), 0, 0);
            for step in line.split_whitespace() {
                match step.split_at(1) {
                    ("+", t) => {
                        let n: Vec<i64> = t.split(',').map(|n| n.parse().unwrap()).collect();
                        // The place in the chunk only tells the ticks apart.
                        let pos = Pos::new(n[0] as i32 * 16 + id % 16, id / 16, n[1] as i32 * 16);
                        let cause = (None, crate::causes::Via::Action);
                        let (trigger, priority) = (n[2] as u64, n[3] as i8);
                        ticks.schedule(Tick { pos, block: 1, trigger, priority, sub: n[4], cause });
                        id += 1;
                    }
                    (_, want) => {
                        now += 1;
                        ticks.collect(now, |_| true);
                        let got: Vec<String> =
                            ticks.due.iter().map(|t| (t.pos.y * 16 + (t.pos.x & 15)).to_string()).collect();
                        assert_eq!(got.join(","), want, "tick {now}");
                        while ticks.next_due().is_some() {}
                        ticks.finish();
                    }
                }
            }
        }
    }
}
