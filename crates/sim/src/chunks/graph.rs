//! How levels spread from chunk to chunk: `DynamicGraphMinFixedPoint` with its
//! `LeveledPriorityQueue`, and `ChunkTracker` over it, where a chunk is one level above the
//! lowest of the eight around it. The order the chunks are settled in is the game's.

use super::table::Chunk;
use super::ticket::Moved;
use crate::world::FxMap;
use std::collections::BTreeMap;

/// The levels a tracker reads and writes.
pub(super) trait Levels {
    /// `getLevel`.
    fn level(&self, c: Chunk) -> i32;
    /// `setLevel`.
    fn set_level(&mut self, c: Chunk, level: i32);
    /// `getLevelFromSource`.
    fn source(&self, c: Chunk) -> i32;
}

/// A `LongLinkedOpenHashSet`: the chunks in the order they were added.
#[derive(Clone, Default)]
struct Queue {
    order: BTreeMap<u64, Chunk>,
    at: FxMap<Chunk, u64>,
    next: u64,
}

impl Queue {
    fn add(&mut self, c: Chunk) {
        if !self.at.contains_key(&c) {
            self.at.insert(c, self.next);
            self.order.insert(self.next, c);
            self.next += 1;
        }
    }

    fn remove(&mut self, c: Chunk) {
        if let Some(n) = self.at.remove(&c) {
            self.order.remove(&n);
        }
    }

    fn pop(&mut self) -> Option<Chunk> {
        let (_, c) = self.order.pop_first()?;
        self.at.remove(&c);
        Some(c)
    }
}

/// A `ChunkTracker`. Edges from its source are those with no `from`.
#[derive(Clone)]
pub(super) struct Graph {
    /// `levelCount`.
    count: i32,
    queues: Vec<Queue>,
    /// `computedLevels`: the level each queued chunk is to have.
    computed: FxMap<Chunk, i32>,
}

fn around(c: Chunk) -> impl Iterator<Item = Chunk> {
    (-1..=1).flat_map(move |x| (-1..=1).map(move |z| (c.0 + x, c.1 + z)))
}

impl Graph {
    pub(super) fn new(count: i32) -> Graph {
        Graph { count, queues: vec![Queue::default(); count as usize], computed: FxMap::default() }
    }

    fn clamp(&self, level: i32) -> i32 {
        level.clamp(0, self.count - 1)
    }

    fn priority(&self, level: i32, computed: i32) -> usize {
        level.min(computed).min(self.count - 1) as usize
    }

    /// `ChunkTracker.update`: the level tickets give `c` is now `level`.
    pub(super) fn update(&mut self, c: Chunk, level: i32, only_decreased: bool, at: &impl Levels) {
        self.check_edge(None, c, level, at.level(c), only_decreased, at);
    }

    /// `update`, as `TicketStorage` tells it.
    pub(super) fn moved(&mut self, m: &Moved, at: &impl Levels) {
        self.update(m.chunk, m.level, m.only_decreased, at);
    }

    /// `checkEdge`.
    fn check_edge(&mut self, from: Option<Chunk>, to: Chunk, new: i32, own: i32, only_decreased: bool, at: &impl Levels) {
        let (new, own) = (self.clamp(new), self.clamp(own));
        let queued = self.computed.get(&to).copied();
        let old = queued.unwrap_or(own);
        let computed =
            if only_decreased { old.min(new) } else { self.clamp(self.computed_level(to, from, new, at)) };
        let old_priority = self.priority(own, old);
        if own != computed {
            let priority = self.priority(own, computed);
            if old_priority != priority && queued.is_some() {
                self.queues[old_priority].remove(to);
            }
            self.queues[priority].add(to);
            self.computed.insert(to, computed);
        } else if queued.is_some() {
            self.queues[old_priority].remove(to);
            self.computed.remove(&to);
        }
    }

    /// `ChunkTracker.getComputedLevel`.
    fn computed_level(&self, c: Chunk, parent: Option<Chunk>, known: i32, at: &impl Levels) -> i32 {
        let mut best = known;
        for n in around(c) {
            let from = (n != c).then_some(n);
            if from != parent {
                best = best.min(from.map_or_else(|| at.source(c), |n| at.level(n) + 1));
                if best == 0 {
                    break;
                }
            }
        }
        best
    }

    /// `checkNeighborsAfterUpdate`, with `checkNeighbor` for each.
    fn check_neighbors(&mut self, c: Chunk, level: i32, only_decreased: bool, at: &impl Levels) {
        if only_decreased && level >= self.count - 2 {
            return;
        }
        for n in around(c).filter(|&n| n != c) {
            let through = self.clamp(level + 1);
            let own = at.level(n);
            if only_decreased {
                self.check_edge(Some(c), n, through, own, true, at);
            } else {
                let old = self.computed.get(&n).copied().unwrap_or_else(|| self.clamp(own));
                if through == old {
                    self.check_edge(Some(c), n, self.count - 1, own, false, at);
                }
            }
        }
    }

    /// `runUpdates` until nothing is left; whether there was anything.
    pub(super) fn run(&mut self, at: &mut impl Levels) -> bool {
        let mut any = false;
        while let Some(c) = self.queues.iter_mut().find_map(Queue::pop) {
            any = true;
            let level = self.clamp(at.level(c));
            let computed = self.computed.remove(&c).expect("a queued chunk has a level");
            if computed < level {
                at.set_level(c, computed);
                self.check_neighbors(c, computed, true, at);
            } else if computed > level {
                at.set_level(c, self.count - 1);
                if computed != self.count - 1 {
                    let priority = self.priority(self.count - 1, computed);
                    self.queues[priority].add(c);
                    self.computed.insert(c, computed);
                }
                self.check_neighbors(c, level, false, at);
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::super::table::Table;
    use super::*;

    /// `SimulationChunkTracker`.
    struct Simulation {
        levels: Table<i32>,
        own: FxMap<Chunk, i32>,
    }

    impl Levels for Simulation {
        fn level(&self, c: Chunk) -> i32 {
            self.levels.get(c).copied().unwrap_or(33)
        }

        fn set_level(&mut self, c: Chunk, level: i32) {
            if level >= 33 {
                self.levels.remove(c);
            } else {
                self.levels.insert(c, level);
            }
        }

        fn source(&self, c: Chunk) -> i32 {
            self.own.get(&c).copied().unwrap_or(45)
        }
    }

    /// The levels and the order the game's own `DynamicGraphMinFixedPoint` and fastutil's
    /// `Long2ByteOpenHashMap` give for the same tickets, printed from them.
    #[test]
    fn levels_spread_and_are_listed_as_the_games() {
        let mut graph = Graph::new(34);
        let mut at = Simulation { levels: Table::new(16), own: FxMap::default() };
        let mut set = |c: Chunk, level: Option<i32>, at: &mut Simulation, run: bool| {
            match level {
                Some(l) => at.own.insert(c, l),
                None => at.own.remove(&c),
            };
            graph.update(c, level.unwrap_or(45), level.is_some(), at);
            if run {
                graph.run(at);
            }
        };
        let list = |at: &Simulation| {
            let all: Vec<String> = at.levels.iter().map(|((x, z), l)| format!("{x},{z},{l}")).collect();
            all.join(" ")
        };
        let want: Vec<&str> = include_str!("order.txt").lines().collect();
        set((5, -7), Some(31), &mut at, true);
        assert_eq!(list(&at), want[0]);
        set((-1, 0), Some(28), &mut at, false);
        set((3, 2), Some(30), &mut at, true);
        assert_eq!(list(&at), want[1]);
        set((-1, 0), None, &mut at, true);
        assert_eq!(list(&at), want[2]);
        set((0, 0), Some(26), &mut at, false);
        set((5, -7), None, &mut at, true);
        set((0, 0), None, &mut at, false);
        set((-40, 12), Some(29), &mut at, true);
        assert_eq!(list(&at), want[3]);
    }
}
