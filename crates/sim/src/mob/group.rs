//! `SpawnGroupData`: what `finalizeSpawn` hands from one mob of a natural group to the next, so
//! that a herd shares its variant, a school its leader and later mobs may be babies.
//!
//! [`Sim::finalize_in_group`] opens a group around one `finalize_spawn`; a type's own reads what
//! is there ([`Sim::group_data`]) and leaves its data for the next mob ([`Sim::start_group`]).
//! Outside a group both do nothing, as when the game passes null and drops what comes back. The
//! riders and mounts a mob brings are given null: [`Sim::outside_group`].

use super::SpawnReason;
use super::kinds::{RabbitVariant, ZombieGroupData};
use crate::Sim;

/// What a group shares, by the `SpawnGroupData` class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroupKind {
    /// `AgeableMobGroupData` itself.
    Ageable,
    /// `FoxGroupData.variant`.
    Fox(&'static str),
    /// `HorseGroupData.variant` and `LlamaGroupData.variant`, by id.
    Horse(i32),
    Llama(i32),
    /// `RabbitGroupData.variant`.
    Rabbit(RabbitVariant),
    /// `AxolotlGroupData.types`.
    Axolotl([usize; 2]),
    /// `WolfPackData.type`.
    Wolf(&'static str),
    /// `SchoolSpawnGroupData.leader`, by entity id.
    School(u64),
    /// `TropicalFishGroupData`: the leader and the packed variant.
    TropicalFish(u64, i32),
    /// `ZombieGroupData`, which `HuskGroupData` only wraps.
    Zombie(ZombieGroupData),
    /// `SpiderEffectsGroupData.effect`.
    Spider(Option<&'static str>),
}

/// One `SpawnGroupData`, with the fields of `AgeableMobGroupData` for the kinds that extend it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupData {
    pub kind: GroupKind,
    /// `groupSize`: how many of the group are finalized.
    pub size: i32,
    /// `babySpawnChance`, or `None` when `shouldSpawnBaby` is false.
    pub baby_chance: Option<f32>,
}

impl GroupData {
    pub(crate) fn new(kind: GroupKind, baby_chance: Option<f32>) -> GroupData {
        GroupData { kind, size: 0, baby_chance }
    }
}

impl Sim {
    /// The `finalize_spawn` of mob `i` as one of a group: `group` is what the one before
    /// returned. Returns what the next is given.
    pub fn finalize_in_group(&mut self, i: usize, reason: SpawnReason, group: Option<GroupData>) -> Option<GroupData> {
        let outer = self.spawn_group.replace(group);
        let kind = self.mob_kind(i);
        kind.finalize_spawn(self, i, reason);
        std::mem::replace(&mut self.spawn_group, outer).flatten()
    }

    /// Runs `f`, which finalizes other mobs, with null group data.
    pub(crate) fn outside_group<R>(&mut self, f: impl FnOnce(&mut Sim) -> R) -> R {
        let group = self.spawn_group.take();
        let r = f(self);
        self.spawn_group = group;
        r
    }

    /// The `groupData` `finalizeSpawn` was given.
    pub(crate) fn group_data(&self) -> Option<GroupData> {
        self.spawn_group.flatten()
    }

    /// Makes `data` the group's data; nothing outside a group.
    pub(crate) fn start_group(&mut self, data: GroupData) {
        if let Some(g) = &mut self.spawn_group {
            *g = Some(data);
        }
    }

    /// `if (groupData == null) groupData = new AgeableMobGroupData(...)`.
    pub(crate) fn default_group(&mut self, baby_chance: Option<f32>) {
        if self.group_data().is_none() {
            self.start_group(GroupData::new(GroupKind::Ageable, baby_chance));
        }
    }

    /// `AgeableMob.finalizeSpawn` before `Mob`'s: by the group's chance, any but its first is a
    /// baby.
    pub(crate) fn ageable_finalize_spawn(&mut self, i: usize) {
        self.default_group(Some(0.05));
        let Some(mut g) = self.group_data() else { return };
        // RANDOM: `level.getRandom().nextFloat() <= getBabySpawnChance()`, only past the first.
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
