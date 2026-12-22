//! How Moonrise 1.2.3 spreads ticket levels and unloads chunks: `ThreadedTicketLevelPropagator`
//! and `ChunkUnloadQueue`, whose orders decide which tick a chunk is unloaded in.

use super::table::{Chunk, Table};
use super::ticket::MAX_LEVEL;
use crate::world::FxMap;

/// `ThreadedTicketLevelPropagator.SECTION_SHIFT` and `getRegionChunkShift`: 64 chunks a side.
const SECTION_SHIFT: i32 = 6;

/// `MoonriseConfig.ChunkSaving.autoSaveInterval`, five minutes.
pub(super) const AUTOSAVE_INTERVAL: u64 = 6000;

/// `MoonriseConfig.ChunkSaving.maxAutoSaveChunksPerTick`.
pub(super) const AUTOSAVES_PER_TICK: usize = 12;

/// `configMinChunkUnloadCount` and `configMinChunkUnloadFraction`.
const LEAST_UNLOADS: usize = 50;
const UNLOAD_FRACTION: f64 = 0.05;

fn section_of((x, z): Chunk) -> Chunk {
    (x >> SECTION_SHIFT, z >> SECTION_SHIFT)
}

/// `convertBetweenTicketLevels`: the propagator counts down from the source, and 0 is no level.
fn converted(level: i32) -> i32 {
    MAX_LEVEL + 1 - level
}

/// A `Linked...Map` of chunks: what is put again stays in its place unless it is moved to the end.
#[derive(Clone, Default)]
struct Linked {
    list: Vec<Option<(Chunk, i32)>>,
    at: FxMap<Chunk, usize>,
}

impl Linked {
    fn put(&mut self, c: Chunk, level: i32) {
        match self.at.get(&c) {
            Some(&i) => self.list[i] = Some((c, level)),
            None => self.put_last(c, level),
        }
    }

    /// `putAndMoveToLast`.
    fn put_last(&mut self, c: Chunk, level: i32) {
        if let Some(i) = self.at.insert(c, self.list.len()) {
            self.list[i] = None;
        }
        self.list.push(Some((c, level)));
    }

    fn remove(&mut self, c: Chunk) {
        if let Some(i) = self.at.remove(&c) {
            self.list[i] = None;
        }
    }

    /// Takes the first `n` out.
    fn take(&mut self, n: usize) -> Vec<Chunk> {
        let taken: Vec<Chunk> = self.list.iter().flatten().take(n).map(|(c, _)| *c).collect();
        let left: Vec<_> = self.list.drain(..).flatten().skip(taken.len()).collect();
        self.at.clear();
        left.into_iter().for_each(|(c, l)| self.put_last(c, l));
        taken
    }

    fn into_values(self) -> impl Iterator<Item = (Chunk, i32)> {
        self.list.into_iter().flatten()
    }
}

/// What a chunk in the increase queue must first be asked (`FLAG_RECHECK_LEVEL`, `FLAG_WRITE_LEVEL`).
#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Plain,
    Recheck,
    Write,
}

/// `ThreadedTicketLevelPropagator`, one thread's worth of it.
#[derive(Clone, Default)]
pub(super) struct Propagator {
    /// Each chunk's level and the level it is a source of.
    levels: FxMap<Chunk, (i32, i32)>,
    /// `updateQueue`: the sections with sources that changed, each with its `queuedSources`.
    queue: Vec<(Chunk, Linked)>,
}

/// The chunks around one, by the bits of the propagator's directions.
fn around((x, z): Chunk) -> impl Iterator<Item = Chunk> {
    (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| (dx, dz))).filter(|d| *d != (0, 0)).map(move |d| (x + d.0, z + d.1))
}

impl Propagator {
    /// `ChunkHolderManager.updateTicketLevel`, with the level tickets give the chunk itself.
    pub(super) fn update(&mut self, c: Chunk, level: i32) {
        let new = converted(level).max(0);
        let source = self.levels.get(&c).map_or(0, |l| l.1);
        let section = section_of(c);
        let queued = self.queue.iter_mut().find(|(s, _)| *s == section);
        match queued {
            Some((_, q)) if source != new || q.at.contains_key(&c) => q.put(c, new),
            None if source != new => {
                let mut q = Linked::default();
                q.put(c, new);
                self.queue.push((section, q));
            }
            _ => {}
        }
    }

    fn level(&self, c: Chunk) -> i32 {
        self.levels.get(&c).map_or(0, |l| l.0)
    }

    fn set_level(&mut self, c: Chunk, level: i32) {
        self.levels.entry(c).or_default().0 = level;
    }

    /// `performUpdates`: the chunks of each section in turn whose level may have changed, with
    /// their ticket levels, in the order they are told of.
    pub(super) fn run(&mut self) -> Vec<Vec<(Chunk, i32)>> {
        std::mem::take(&mut self.queue).into_iter().map(|(_, q)| self.update_section(q)).collect()
    }

    fn update_section(&mut self, queued: Linked) -> Vec<(Chunk, i32)> {
        let mut updated = Linked::default();
        let (mut more, mut less) = (Vec::new(), Vec::new());
        for (c, new) in queued.into_values() {
            let (level, source) = self.levels.get(&c).copied().unwrap_or_default();
            if source == new {
                continue;
            }
            if source < level && new <= level || new == level {
                self.levels.insert(c, (level, new));
                continue;
            }
            self.levels.insert(c, (new, new));
            updated.put(c, new);
            if new != 0 {
                more.push((c, new, Entry::Plain));
            }
            if new < level {
                less.push((c, level));
            }
        }
        self.decrease(less, &mut more, &mut updated);
        self.increase(more, &mut updated);
        let done: Vec<(Chunk, i32)> = updated.into_values().collect();
        for (c, _) in &done {
            if self.levels.get(c) == Some(&(0, 0)) {
                self.levels.remove(c);
            }
        }
        done.into_iter().map(|(c, l)| (c, converted(l))).collect()
    }

    /// `performDecrease`.
    fn decrease(&mut self, mut queue: Vec<(Chunk, i32)>, more: &mut Vec<(Chunk, i32, Entry)>, updated: &mut Linked) {
        let mut next = 0;
        while let Some(&(c, from)) = queue.get(next) {
            next += 1;
            for n in around(c) {
                let (level, source) = self.levels.get(&n).copied().unwrap_or_default();
                if level == 0 {
                    continue;
                }
                if level > from - 1 {
                    more.push((n, level, Entry::Recheck));
                    continue;
                }
                self.set_level(n, 0);
                updated.put_last(n, 0);
                if source != 0 {
                    more.push((n, source, Entry::Write));
                }
                queue.push((n, from - 1));
            }
        }
    }

    /// `performIncrease`.
    fn increase(&mut self, mut queue: Vec<(Chunk, i32, Entry)>, updated: &mut Linked) {
        let mut next = 0;
        while let Some(&(c, level, entry)) = queue.get(next) {
            next += 1;
            match entry {
                Entry::Recheck if self.level(c) != level => continue,
                Entry::Write => {
                    self.set_level(c, level);
                    updated.put(c, level);
                }
                _ => {}
            }
            for n in around(c) {
                if self.level(n) >= level - 1 {
                    continue;
                }
                self.set_level(n, level - 1);
                updated.put_last(n, level - 1);
                if level - 1 > 1 {
                    queue.push((n, level - 1, Entry::Plain));
                }
            }
        }
    }
}

/// `ChunkUnloadQueue`: sections in the order they came, each with its chunks in theirs.
#[derive(Clone, Default)]
pub(super) struct UnloadQueue {
    sections: Vec<(Chunk, Linked)>,
}

impl UnloadQueue {
    pub(super) fn add(&mut self, c: Chunk) {
        let section = section_of(c);
        let i = self.sections.iter().position(|(s, _)| *s == section).unwrap_or_else(|| {
            self.sections.push((section, Linked::default()));
            self.sections.len() - 1
        });
        self.sections[i].1.put(c, 0);
    }

    pub(super) fn remove(&mut self, c: Chunk) {
        for (_, list) in &mut self.sections {
            list.remove(c);
        }
        self.sections.retain(|(_, l)| !l.at.is_empty());
    }

    pub(super) fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// `ChunkHolderManager.processUnloads`: the chunks to unload in this tick.
    pub(super) fn take(&mut self) -> Vec<Chunk> {
        let queued: usize = self.sections.iter().map(|(_, l)| l.at.len()).sum();
        let most = LEAST_UNLOADS.max((UNLOAD_FRACTION * queued as f64).round() as usize);
        let mut taken = Vec::new();
        for (_, list) in &mut self.sections {
            taken.extend(list.take(most - taken.len()));
        }
        self.sections.retain(|(_, l)| !l.at.is_empty());
        taken
    }
}

/// The chunks whose tickets run out, in the order `ChunkHolderManager.tick` goes through them:
/// section by section, each by its table.
pub(super) fn expiring(chunks: impl Iterator<Item = Chunk>) -> Vec<Chunk> {
    let mut sections: Vec<(Chunk, Table<()>)> = Vec::new();
    for c in chunks {
        let i = sections.iter().position(|(s, _)| *s == section_of(c)).unwrap_or_else(|| {
            sections.push((section_of(c), Table::new(16)));
            sections.len() - 1
        });
        sections[i].1.insert(c, ());
    }
    sections.iter().flat_map(|(_, t)| t.iter().map(|(c, _)| c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels are those the nearest source gives, however sources come and go.
    #[test]
    fn levels_are_what_the_sources_give() {
        let mut p = Propagator::default();
        let mut sources: FxMap<Chunk, i32> = FxMap::default();
        let mut told: FxMap<Chunk, i32> = FxMap::default();
        let steps = [((0, 0), 31), ((3, 1), 33), ((-2, 5), 31), ((0, 0), 45), ((3, 1), 31), ((3, 1), 40), ((-2, 5), 45)];
        for (c, level) in steps {
            sources.insert(c, level);
            p.update(c, level);
            for (c, level) in p.run().concat() {
                told.insert(c, level);
            }
            for x in -20..=20 {
                for z in -20..=20 {
                    let far = |(c, l): (&Chunk, &i32)| l + (c.0 - x).abs().max((c.1 - z).abs());
                    let want = sources.iter().map(far).min().unwrap().min(45);
                    assert_eq!(told.get(&(x, z)).copied().unwrap_or(45), want, "{x} {z}");
                }
            }
        }
    }

    /// 50 a tick from the section that came first on, and a twentieth where that is more.
    #[test]
    fn a_tick_unloads_so_many() {
        let mut q = UnloadQueue::default();
        (0..40).for_each(|x| q.add((x, 0)));
        (0..40).for_each(|x| q.add((x, -1)));
        q.remove((3, 0));
        let first = q.take();
        assert_eq!((first.len(), first[38], first[39]), (50, (39, 0), (0, -1)));
        assert_eq!(q.take().len(), 29);
        assert!(q.is_empty());
        (0..64).flat_map(|x| (0..64).map(move |z| (x, z))).for_each(|c| q.add(c));
        assert_eq!(q.take().len(), 205);
    }
}
