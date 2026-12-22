//! A `Long2...OpenHashMap` of fastutil keyed by `ChunkPos.pack`, that lists its chunks in the
//! order the game's would: the order chunks get their random ticks in follows it.

/// A chunk by its coordinates.
pub type Chunk = (i32, i32);

/// `HashCommon.mix` of `ChunkPos.pack`.
fn mix((x, z): Chunk) -> usize {
    let packed = (x as u32 as u64) | ((z as u32 as u64) << 32);
    let h = packed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let h = h ^ (h >> 32);
    (h ^ (h >> 16)) as usize
}

/// `HashCommon.arraySize` at the default load factor, three quarters.
fn array_size(expected: usize) -> usize {
    (expected * 4).div_ceil(3).next_power_of_two().max(2)
}

/// `HashCommon.maxFill`.
fn max_fill(n: usize) -> usize {
    (n * 3).div_ceil(4).min(n - 1)
}

#[derive(Clone, Debug)]
pub(crate) struct Table<V> {
    slots: Vec<Option<(Chunk, V)>>,
    /// The value of chunk (0, 0), whose key is 0 and so kept apart.
    zero: Option<V>,
    size: usize,
    /// `minN`: the table never shrinks below what it was made with.
    least: usize,
}

impl<V> Table<V> {
    pub(crate) fn new(expected: usize) -> Table<V> {
        let least = array_size(expected);
        Table { slots: empty(least), zero: None, size: 0, least }
    }

    /// The slot holding `k`, or the empty one it would go in.
    fn slot(&self, k: Chunk) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = mix(k) & mask;
        while self.slots[i].as_ref().is_some_and(|(o, _)| *o != k) {
            i = (i + 1) & mask;
        }
        i
    }

    pub(crate) fn get(&self, k: Chunk) -> Option<&V> {
        if k == (0, 0) { self.zero.as_ref() } else { self.slots[self.slot(k)].as_ref().map(|(_, v)| v) }
    }

    pub(crate) fn get_mut(&mut self, k: Chunk) -> Option<&mut V> {
        if k == (0, 0) {
            return self.zero.as_mut();
        }
        let i = self.slot(k);
        self.slots[i].as_mut().map(|(_, v)| v)
    }

    pub(crate) fn insert(&mut self, k: Chunk, v: V) {
        if let Some(old) = self.get_mut(k) {
            *old = v;
            return;
        }
        if k == (0, 0) {
            self.zero = Some(v);
        } else {
            let i = self.slot(k);
            self.slots[i] = Some((k, v));
        }
        self.size += 1;
        if self.size > max_fill(self.slots.len()) {
            self.rehash(array_size(self.size + 1));
        }
    }

    pub(crate) fn remove(&mut self, k: Chunk) -> Option<V> {
        let gone = if k == (0, 0) {
            self.zero.take()?
        } else {
            let i = self.slot(k);
            let (_, v) = self.slots[i].take()?;
            self.shift(i);
            v
        };
        self.size -= 1;
        let n = self.slots.len();
        if n > self.least && self.size < max_fill(n) / 4 && n > 16 {
            self.rehash(n / 2);
        }
        Some(gone)
    }

    /// `shiftKeys`: closes the gap at `gap`.
    fn shift(&mut self, gap: usize) {
        self.shift_noting(gap, &mut Vec::new());
    }

    /// The iterator's `shiftKeys`: also notes what moves from the first slots to the last.
    fn shift_noting(&mut self, mut gap: usize, wrapped: &mut Vec<Chunk>) {
        let mask = self.slots.len() - 1;
        let mut i = gap;
        loop {
            i = (i + 1) & mask;
            let Some((k, _)) = &self.slots[i] else { return };
            let home = mix(*k) & mask;
            let movable = if gap <= i { gap >= home || home > i } else { gap >= home && home > i };
            if movable {
                if i < gap {
                    wrapped.push(*k);
                }
                self.slots[gap] = self.slots[i].take();
                gap = i;
            }
        }
    }

    /// `rehash`: moves the entries over from the last slot to the first.
    fn rehash(&mut self, n: usize) {
        let old = std::mem::replace(&mut self.slots, empty(n));
        for (k, v) in old.into_iter().rev().flatten() {
            let i = self.slot(k);
            self.slots[i] = Some((k, v));
        }
    }

    /// The iterator's `remove`, which never shrinks the table.
    pub(crate) fn remove_iterated(&mut self, k: Chunk) {
        if k == (0, 0) {
            self.zero = None;
        } else {
            let i = self.slot(k);
            self.slots[i] = None;
            self.shift(i);
        }
        self.size -= 1;
    }

    /// Goes over the entries as the map's iterator does, dropping those `keep` is false for with
    /// its `remove`: what that moves from the first slots to the last comes again at the end.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(Chunk, &mut V) -> bool) {
        if self.zero.as_mut().is_some_and(|v| !keep((0, 0), v)) {
            self.zero = None;
            self.size -= 1;
        }
        let mut wrapped = Vec::new();
        for i in (0..self.slots.len()).rev() {
            if self.slots[i].as_mut().is_some_and(|(k, v)| !keep(*k, v)) {
                self.slots[i] = None;
                self.size -= 1;
                self.shift_noting(i, &mut wrapped);
            }
        }
        for k in wrapped {
            if self.get_mut(k).is_some_and(|v| !keep(k, v)) {
                self.remove(k);
            }
        }
    }

    /// The entries as the map's iterator gives them: chunk (0, 0), then the slots from the last.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (Chunk, &V)> {
        self.zero.iter().map(|v| ((0, 0), v)).chain(self.slots.iter().rev().flatten().map(|(k, v)| (*k, v)))
    }
}

fn empty<V>(n: usize) -> Vec<Option<(Chunk, V)>> {
    std::iter::repeat_with(|| None).take(n).collect()
}
