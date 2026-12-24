//! The keys of a fastutil `Object2ObjectOpenHashMap<BlockPos, ...>` in the order it lists them, as
//! `ChunkAccess.blockEntities` holds the block entities of a chunk.

use rdk_core::Pos;

#[derive(Clone, Debug)]
pub(crate) struct PosTable {
    slots: Vec<Option<Pos>>,
    size: usize,
}

/// `HashCommon.arraySize(16, 0.75)`, which the map starts with and never shrinks below.
const LEAST: usize = 32;

/// `HashCommon.mix` of `Vec3i.hashCode`.
fn mix(p: Pos) -> usize {
    let hash = p.y.wrapping_add(p.z.wrapping_mul(31)).wrapping_mul(31).wrapping_add(p.x);
    let h = (hash as u32).wrapping_mul(0x9e37_79b9);
    (h ^ (h >> 16)) as usize
}

/// `HashCommon.maxFill` at a load factor of 0.75.
fn max_fill(n: usize) -> usize {
    (n * 3).div_ceil(4).min(n - 1)
}

impl Default for PosTable {
    fn default() -> PosTable {
        PosTable { slots: vec![None; LEAST], size: 0 }
    }
}

impl PosTable {
    /// The slot holding `p`, or the empty one it would go in.
    fn slot(&self, p: Pos) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = mix(p) & mask;
        while self.slots[i].is_some_and(|o| o != p) {
            i = (i + 1) & mask;
        }
        i
    }

    pub(crate) fn add(&mut self, p: Pos) {
        let i = self.slot(p);
        if self.slots[i].replace(p).is_some() {
            return;
        }
        self.size += 1;
        if self.size > max_fill(self.slots.len()) {
            self.rehash(((self.size + 1) * 4).div_ceil(3).next_power_of_two());
        }
    }

    pub(crate) fn remove(&mut self, p: Pos) {
        let mut gap = self.slot(p);
        if self.slots[gap].take().is_none() {
            return;
        }
        // `shiftKeys`.
        let mask = self.slots.len() - 1;
        let mut i = gap;
        loop {
            i = (i + 1) & mask;
            let Some(k) = self.slots[i] else { break };
            let home = mix(k) & mask;
            if if gap <= i { gap >= home || home > i } else { gap >= home && home > i } {
                self.slots[gap] = self.slots[i].take();
                gap = i;
            }
        }
        self.size -= 1;
        let n = self.slots.len();
        if n > LEAST && self.size < max_fill(n) / 4 {
            self.rehash(n / 2);
        }
    }

    fn rehash(&mut self, n: usize) {
        let old = std::mem::replace(&mut self.slots, vec![None; n]);
        for p in old.into_iter().rev().flatten() {
            let i = self.slot(p);
            self.slots[i] = Some(p);
        }
    }

    /// From the last slot to the first, as fastutil iterates.
    pub(crate) fn list(&self) -> Vec<Pos> {
        self.slots.iter().rev().flatten().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_lists_positions_as_fastutil_does() {
        let text = include_str!("../tests/data/pos_table.txt");
        let pos = |s: &str| {
            let n: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
            Pos::new(n[0], n[1], n[2])
        };
        let mut runs = 0;
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let (steps, left) = line.split_once('|').unwrap();
            let mut t = PosTable::default();
            for step in steps.split_whitespace() {
                match step.split_at(1) {
                    ("+", p) => t.add(pos(p)),
                    (_, p) => t.remove(pos(p)),
                }
            }
            assert_eq!(t.list(), left.split_whitespace().map(pos).collect::<Vec<_>>(), "run {runs}");
            runs += 1;
        }
        assert_eq!(runs, 12);
    }
}
