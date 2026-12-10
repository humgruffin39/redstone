//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod cow;
mod dolphin;
mod fish;
mod silverfish;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use cow::Cow;
pub use dolphin::{Dolphin, DolphinExt};
pub use fish::{
    DYE_COLORS, Fish, FishExt, FishType, SalmonVariant, TROPICAL_PATTERNS, common_tropical_variant,
    pack_tropical_variant, tropical_colors, tropical_pattern,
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
        "minecraft:cod" => &fish::COD,
        "minecraft:cow" => &Cow,
        "minecraft:dolphin" => &Dolphin,
        "minecraft:pufferfish" => &fish::PUFFERFISH,
        "minecraft:salmon" => &fish::SALMON,
        "minecraft:silverfish" => &Silverfish,
        "minecraft:tropical_fish" => &fish::TROPICAL_FISH,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:cod",
    "minecraft:cow",
    "minecraft:dolphin",
    "minecraft:pufferfish",
    "minecraft:salmon",
    "minecraft:silverfish",
    "minecraft:tropical_fish",
];
