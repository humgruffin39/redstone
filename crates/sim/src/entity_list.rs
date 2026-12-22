//! The entities of the level in the order they tick, with what every search asks first.
//!
//! An [`Entity`] is large, so a search that looks into each of thousands of them spends its time
//! waiting for memory, and every mob searches several times a tick. The ids, the sections and which
//! are players are kept here side by side as well. Changing the order or the number of entities, an
//! id or a section goes through this type, which keeps them in step.

use crate::entity::Entity;
use crate::{EntityKind, entity};
use std::ops::{Deref, DerefMut};

pub(crate) type Section = (i32, i32, i32);

/// The section of an entity whose position was changed behind the list's back.
const UNKNOWN: Section = (i32::MIN, i32::MIN, i32::MIN);

#[derive(Clone, Default)]
pub(crate) struct EntityList {
    list: Vec<Entity>,
    uids: Vec<u64>,
    /// How many of `uids` from the first on ascend: nearly all, as most entities stay in the order
    /// they were made in.
    sorted: usize,
    sections: Vec<Section>,
    players: Vec<bool>,
}

fn is_player(e: &Entity) -> bool {
    matches!(&e.kind, EntityKind::Living(l) if l.player.is_some())
}

impl EntityList {
    pub(crate) fn push(&mut self, e: Entity) {
        self.insert(self.list.len(), e);
    }

    pub(crate) fn insert(&mut self, i: usize, e: Entity) {
        self.uids.insert(i, e.uid);
        self.resort(i);
        self.sections.insert(i, entity::section_of(e.pos));
        self.players.insert(i, is_player(&e));
        self.list.insert(i, e);
    }

    pub(crate) fn remove(&mut self, i: usize) -> Entity {
        self.uids.remove(i);
        self.resort(i);
        self.sections.remove(i);
        self.players.remove(i);
        self.list.remove(i)
    }

    /// Takes out the entities from index `from` on.
    pub(crate) fn split_off(&mut self, from: usize) -> Vec<Entity> {
        self.uids.truncate(from);
        self.sorted = self.sorted.min(from);
        self.sections.truncate(from);
        self.players.truncate(from);
        self.list.split_off(from)
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&Entity) -> bool) {
        self.take_if(|e| !keep(e));
    }

    /// Takes out the entities `gone` says, in order.
    pub(crate) fn take_if(&mut self, gone: impl Fn(&Entity) -> bool) -> Vec<Entity> {
        if !self.list.iter().any(&gone) {
            return Vec::new();
        }
        let (gone, kept) = std::mem::take(self).list.into_iter().partition(gone);
        self.extend::<Vec<_>>(kept);
        gone
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Gives entity `i` the id `uid`.
    pub(crate) fn renumber(&mut self, i: usize, uid: u64) {
        self.uids[i] = uid;
        self.resort(i);
        self.list[i].uid = uid;
    }

    /// Keeps the section entity `i` has moved to.
    pub(crate) fn moved(&mut self, i: usize, section: Section) {
        self.sections[i] = section;
    }

    /// The entities, to move without telling: their sections are worked out at each search from now.
    pub(crate) fn untracked(&mut self) -> &mut [Entity] {
        self.sections.fill(UNKNOWN);
        &mut self.list
    }

    /// The index of the entity `uid` that is alive.
    pub(crate) fn alive(&self, uid: u64) -> Option<usize> {
        let (ascending, rest) = self.uids.split_at(self.sorted);
        let first = ascending.binary_search(&uid).ok();
        let more = rest.iter().enumerate().filter(|&(_, u)| *u == uid).map(|(i, _)| self.sorted + i);
        first.into_iter().chain(more).find(|&i| self.list[i].alive)
    }

    /// Counts the ascending ids again after a change at index `i`.
    fn resort(&mut self, i: usize) {
        self.sorted = self.sorted.min(i);
        while self.sorted < self.uids.len() && (self.sorted == 0 || self.uids[self.sorted - 1] < self.uids[self.sorted]) {
            self.sorted += 1;
        }
    }

    /// The players alive, in order.
    pub(crate) fn players(&self) -> Vec<usize> {
        self.players.iter().enumerate().filter(|&(i, p)| *p && self.list[i].alive).map(|(i, _)| i).collect()
    }

    /// The entities in the sections from `low` to `high`, alive or not, in order.
    pub(crate) fn in_sections(&self, low: Section, high: Section) -> impl Iterator<Item = usize> + '_ {
        self.sections.iter().enumerate().filter_map(move |(i, &s)| {
            let s = if s == UNKNOWN { entity::section_of(self.list[i].pos) } else { s };
            let within =
                (low.0..=high.0).contains(&s.0) && (low.1..=high.1).contains(&s.1) && (low.2..=high.2).contains(&s.2);
            within.then_some(i)
        })
    }

    /// Whether what is kept beside the entities still holds for each.
    pub(crate) fn in_step(&self) -> bool {
        let kept = self.uids.iter().zip(&self.sections).zip(&self.players);
        self.uids.len() == self.list.len()
            && self.uids[..self.sorted].is_sorted_by(|a, b| a < b)
            && self.list.iter().zip(kept).all(|(e, ((&uid, &s), &p))| {
                e.uid == uid && (s == UNKNOWN || s == entity::section_of(e.pos)) && is_player(e) == p
            })
    }
}

impl Extend<Entity> for EntityList {
    fn extend<T: IntoIterator<Item = Entity>>(&mut self, new: T) {
        for e in new {
            self.push(e);
        }
    }
}

impl Deref for EntityList {
    type Target = [Entity];
    fn deref(&self) -> &[Entity] {
        &self.list
    }
}

impl DerefMut for EntityList {
    fn deref_mut(&mut self) -> &mut [Entity] {
        &mut self.list
    }
}
