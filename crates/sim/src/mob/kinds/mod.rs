//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod cow;
mod silverfish;
mod skeleton;
mod zombie;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use cow::Cow;
pub use silverfish::Silverfish;
pub use skeleton::{Bogged, Parched, Skeleton, SkeletonExt, Stray, WitherSkeleton};
pub use zombie::{
    Drowned, Giant, Husk, PROFESSIONS, SpearUseGoal, Variant as ZombieVariant, Zombie, ZombieExt, ZombieGroupData,
    ZombieVillager, ZombifiedPiglin,
};

use super::MobKind;

/// A mob type whose own AI is not copied: it runs as a plain `Mob` with no goals.
#[derive(Debug)]
pub struct Unported;

impl MobKind for Unported {
    fn copied(&self) -> bool {
        false
    }
}

/// The kind of the mob type `id` (`minecraft:cow`...).
pub fn kind_of(id: &str) -> &'static dyn MobKind {
    match id {
        "minecraft:armadillo" => &Armadillo,
        "minecraft:cow" => &Cow,
        "minecraft:silverfish" => &Silverfish,
        "minecraft:zombie" => &Zombie,
        "minecraft:husk" => &Husk,
        "minecraft:drowned" => &Drowned,
        "minecraft:zombie_villager" => &ZombieVillager,
        "minecraft:zombified_piglin" => &ZombifiedPiglin,
        "minecraft:giant" => &Giant,
        "minecraft:skeleton" => &Skeleton,
        "minecraft:stray" => &Stray,
        "minecraft:bogged" => &Bogged,
        "minecraft:parched" => &Parched,
        "minecraft:wither_skeleton" => &WitherSkeleton,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:cow",
    "minecraft:silverfish",
    "minecraft:zombie",
    "minecraft:husk",
    "minecraft:drowned",
    "minecraft:zombie_villager",
    "minecraft:zombified_piglin",
    "minecraft:giant",
    "minecraft:skeleton",
    "minecraft:stray",
    "minecraft:bogged",
    "minecraft:parched",
    "minecraft:wither_skeleton",
];
