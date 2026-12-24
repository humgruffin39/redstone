//! `SpawnGroupData`: what `finalizeSpawn` hands from one mob of a natural group to the next.
//! Outside a [`Sim::finalize_in_group`], [`Sim::start_group`] does nothing, as when the game passes
//! null and drops the result.

use super::SpawnReason;
use super::kinds::{RabbitVariant, ZombieGroupData};
use crate::Sim;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroupKind {
    Ageable,
    Fox(&'static str),
    /// A variant id, as for `Llama`.
    Horse(i32),
    Llama(i32),
    Rabbit(RabbitVariant),
    Axolotl([usize; 2]),
    Wolf(&'static str),
    /// The entity id of the leader.
    School(u64),
    /// The entity id of the leader and the packed variant.
    TropicalFish(u64, i32),
    /// Also covers `HuskGroupData`, which only wraps it.
    Zombie(ZombieGroupData),
    Spider(Option<&'static str>),
}

/// Holds the fields of `AgeableMobGroupData` too, for the kinds that extend it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupData {
    pub kind: GroupKind,
    /// How many of the group are finalized.
    pub size: i32,
    /// `None` when `shouldSpawnBaby` is false.
    pub baby_chance: Option<f32>,
}

impl GroupData {
    pub(crate) fn new(kind: GroupKind, baby_chance: Option<f32>) -> GroupData {
        GroupData { kind, size: 0, baby_chance }
    }
}

impl Sim {
    /// `group` is what the mob before returned; returns what the next one is given.
    pub fn finalize_in_group(&mut self, i: usize, reason: SpawnReason, group: Option<GroupData>) -> Option<GroupData> {
        let outer = self.spawn_group.replace(group);
        let kind = self.mob_kind(i);
        kind.finalize_spawn(self, i, reason);
        std::mem::replace(&mut self.spawn_group, outer).flatten()
    }

    /// For the riders and mounts a mob brings, which get null group data.
    pub(crate) fn outside_group<R>(&mut self, f: impl FnOnce(&mut Sim) -> R) -> R {
        let group = self.spawn_group.take();
        let r = f(self);
        self.spawn_group = group;
        r
    }

    pub(crate) fn group_data(&self) -> Option<GroupData> {
        self.spawn_group.flatten()
    }

    /// Does nothing outside a group.
    pub(crate) fn start_group(&mut self, data: GroupData) {
        if let Some(g) = &mut self.spawn_group {
            *g = Some(data);
        }
    }

    pub(crate) fn default_group(&mut self, baby_chance: Option<f32>) {
        if self.group_data().is_none() {
            self.start_group(GroupData::new(GroupKind::Ageable, baby_chance));
        }
    }

    /// The part of `AgeableMob.finalizeSpawn` before `Mob.finalizeSpawn`.
    pub(crate) fn ageable_finalize_spawn(&mut self, i: usize) {
        self.default_group(Some(0.05));
        let Some(mut g) = self.group_data() else { return };
        // RANDOM: this draws only past the first mob of the group.
        if let Some(chance) = g.baby_chance
            && g.size > 0
            && self.random.next_float() <= chance
        {
            let age = self.mob_kind(i).baby_start_age();
            self.mob_set_age(i, age);
        }
        g.size += 1;
        self.start_group(g);
    }
}
