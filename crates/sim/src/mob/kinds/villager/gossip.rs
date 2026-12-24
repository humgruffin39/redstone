//! The game keeps gossip in hash maps, whose order follows random UUIDs. The simulator uses
//! insertion order instead, which matters only to `selectGossipsForTransfer`.

use crate::random::LegacyRandom;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GossipType {
    MajorNegative,
    MinorNegative,
    MinorPositive,
    MajorPositive,
    Trading,
}

impl GossipType {
    pub const ALL: [GossipType; 5] = [
        GossipType::MajorNegative,
        GossipType::MinorNegative,
        GossipType::MinorPositive,
        GossipType::MajorPositive,
        GossipType::Trading,
    ];

    pub fn name(self) -> &'static str {
        match self {
            GossipType::MajorNegative => "major_negative",
            GossipType::MinorNegative => "minor_negative",
            GossipType::MinorPositive => "minor_positive",
            GossipType::MajorPositive => "major_positive",
            GossipType::Trading => "trading",
        }
    }

    pub fn parse(name: &str) -> Option<GossipType> {
        GossipType::ALL.into_iter().find(|t| t.name() == name)
    }

    pub fn weight(self) -> i32 {
        match self {
            GossipType::MajorNegative => -5,
            GossipType::MinorNegative => -1,
            GossipType::MinorPositive => 1,
            GossipType::MajorPositive => 5,
            GossipType::Trading => 1,
        }
    }

    pub fn max(self) -> i32 {
        match self {
            GossipType::MajorNegative => 100,
            GossipType::MinorNegative => 200,
            GossipType::MinorPositive => 25,
            GossipType::MajorPositive => 20,
            GossipType::Trading => 25,
        }
    }

    pub fn decay_per_day(self) -> i32 {
        match self {
            GossipType::MajorNegative => 10,
            GossipType::MinorNegative => 20,
            GossipType::MinorPositive => 1,
            GossipType::MajorPositive => 0,
            GossipType::Trading => 2,
        }
    }

    pub fn decay_per_transfer(self) -> i32 {
        match self {
            GossipType::MajorNegative => 10,
            GossipType::MinorNegative => 20,
            GossipType::MinorPositive => 5,
            GossipType::MajorPositive => 20,
            GossipType::Trading => 20,
        }
    }
}

pub const DISCARD_THRESHOLD: i32 = 2;

#[derive(Clone, Debug, Default)]
pub struct GossipContainer {
    gossips: Vec<(u64, Vec<(GossipType, i32)>)>,
}

impl GossipContainer {
    fn get_or_create(&mut self, target: u64) -> &mut Vec<(GossipType, i32)> {
        if let Some(i) = self.gossips.iter().position(|(t, _)| *t == target) {
            return &mut self.gossips[i].1;
        }
        self.gossips.push((target, Vec::new()));
        &mut self.gossips.last_mut().expect("pushed").1
    }

    /// Unlike `add`, this keeps a value over the type's maximum, as saved data may hold.
    pub fn put(&mut self, target: u64, kind: GossipType, value: i32) {
        let e = self.get_or_create(target);
        match e.iter_mut().find(|(k, _)| *k == kind) {
            Some(old) => old.1 = value,
            None => e.push((kind, value)),
        }
    }

    pub fn get(&self, target: u64, kind: GossipType) -> i32 {
        self.gossips
            .iter()
            .find(|(t, _)| *t == target)
            .and_then(|(_, e)| e.iter().find(|(k, _)| *k == kind))
            .map_or(0, |e| e.1)
    }

    pub fn entries(&self) -> Vec<(u64, GossipType, i32)> {
        self.gossips.iter().flat_map(|(t, e)| e.iter().map(move |&(k, v)| (*t, k, v))).collect()
    }

    pub fn decay(&mut self) {
        for (_, e) in &mut self.gossips {
            e.retain_mut(|(k, v)| {
                *v -= k.decay_per_day();
                *v >= DISCARD_THRESHOLD
            });
        }
        self.gossips.retain(|(_, e)| !e.is_empty());
    }

    fn select_for_transfer(&self, random: &mut LegacyRandom, max_count: i32) -> Vec<(u64, GossipType, i32)> {
        let entries = self.entries();
        if entries.is_empty() {
            return Vec::new();
        }
        let mut ranges = Vec::with_capacity(entries.len());
        let mut end = 0;
        for &(_, k, v) in &entries {
            end += (v * k.weight()).abs();
            ranges.push(end - 1);
        }
        let mut picked: Vec<usize> = Vec::new();
        for _ in 0..max_count {
            let choice = random.next_int(end);
            // `Arrays.binarySearch`. The ranges strictly increase, so this is the first range end
            // not below the choice.
            let idx = ranges.partition_point(|&r| r < choice);
            if !picked.contains(&idx) {
                picked.push(idx);
            }
        }
        picked.into_iter().map(|i| entries[i]).collect()
    }

    /// Returns how many entries were picked, including those too weak to keep.
    pub fn transfer_from(&mut self, source: &GossipContainer, random: &mut LegacyRandom, max_count: i32) -> usize {
        let picked = source.select_for_transfer(random, max_count);
        for &(t, k, v) in &picked {
            let decayed = v - k.decay_per_transfer();
            if decayed >= DISCARD_THRESHOLD {
                let e = self.get_or_create(t);
                match e.iter_mut().find(|(kk, _)| *kk == k) {
                    Some(old) => old.1 = old.1.max(decayed),
                    None => e.push((k, decayed)),
                }
            }
        }
        picked.len()
    }

    pub fn reputation(&self, target: u64, types: impl Fn(GossipType) -> bool) -> i32 {
        self.gossips
            .iter()
            .find(|(t, _)| *t == target)
            .map_or(0, |(_, e)| e.iter().filter(|(k, _)| types(*k)).map(|&(k, v)| v * k.weight()).sum())
    }

    pub fn add(&mut self, target: u64, kind: GossipType, amount: i32) {
        let e = self.get_or_create(target);
        match e.iter_mut().find(|(k, _)| *k == kind) {
            Some(old) => {
                let sum = old.1 + amount;
                old.1 = if sum > kind.max() { kind.max().max(old.1) } else { sum };
            }
            None => e.push((kind, amount)),
        }
        if let Some(v) = e.iter_mut().find(|(k, _)| *k == kind) {
            if v.1 > kind.max() {
                v.1 = kind.max();
            }
            if v.1 < DISCARD_THRESHOLD {
                e.retain(|(k, _)| *k != kind);
            }
        }
        if e.is_empty() {
            self.gossips.retain(|(t, _)| *t != target);
        }
    }

    pub fn remove_amount(&mut self, target: u64, kind: GossipType, amount: i32) {
        self.add(target, kind, -amount);
    }

    pub fn clear(&mut self) {
        self.gossips.clear();
    }

    pub fn len(&self) -> usize {
        self.gossips.iter().map(|(_, e)| e.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.gossips.is_empty()
    }
}
