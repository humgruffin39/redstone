//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod cow;
mod horse;
mod silverfish;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use cow::Cow;
pub use horse::{
    Equine, EquineType, HORSE_MARKINGS, HORSE_VARIANTS, HorseExt, LLAMA_VARIANTS, LlamaAttackWolfGoal,
    LlamaHurtByTargetGoal, SkeletonTrapGoal, TraderLlamaDefendWanderingTraderGoal, create_offspring_attribute,
};
pub use silverfish::Silverfish;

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
        "minecraft:donkey" => &Equine(EquineType::Donkey),
        "minecraft:horse" => &Equine(EquineType::Horse),
        "minecraft:llama" => &Equine(EquineType::Llama),
        "minecraft:mule" => &Equine(EquineType::Mule),
        "minecraft:skeleton_horse" => &Equine(EquineType::SkeletonHorse),
        "minecraft:trader_llama" => &Equine(EquineType::TraderLlama),
        "minecraft:zombie_horse" => &Equine(EquineType::ZombieHorse),
        "minecraft:silverfish" => &Silverfish,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:cow",
    "minecraft:donkey",
    "minecraft:horse",
    "minecraft:llama",
    "minecraft:mule",
    "minecraft:silverfish",
    "minecraft:skeleton_horse",
    "minecraft:trader_llama",
    "minecraft:zombie_horse",
];
