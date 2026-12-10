//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod cow;
mod feline;
mod fox;
mod parrot;
mod silverfish;
mod tamable;
mod wolf;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use cow::Cow;
pub use feline::{
    Cat, CatRelaxOnOwnerGoal, CatTemptGoal, FelineAvoidEntityGoal, FelineExt, Ocelot, OcelotTemptGoal, feline_ext,
};
pub use fox::{Fox, FoxExt, fox_ext};
pub use parrot::{PARROT_VARIANTS, Parrot, ParrotExt, ParrotWanderGoal, parrot_ext};
pub use silverfish::Silverfish;
pub use tamable::TamableAnimalPanicGoal;
pub use wolf::{Wolf, WolfAvoidEntityGoal, WolfExt, wolf_ext};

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
        "minecraft:cat" => &Cat,
        "minecraft:cow" => &Cow,
        "minecraft:fox" => &Fox,
        "minecraft:ocelot" => &Ocelot,
        "minecraft:parrot" => &Parrot,
        "minecraft:silverfish" => &Silverfish,
        "minecraft:wolf" => &Wolf,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:cat",
    "minecraft:cow",
    "minecraft:fox",
    "minecraft:ocelot",
    "minecraft:parrot",
    "minecraft:silverfish",
    "minecraft:wolf",
];
