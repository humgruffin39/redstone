//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod cow;
mod illager;
mod raider;
mod ravager;
mod silverfish;
mod spellcaster;
mod wandering_trader;
mod witch;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use cow::Cow;
pub use illager::{Pillager, Vindicator};
pub use raider::RaiderExt;
pub use ravager::Ravager;
pub use silverfish::Silverfish;
pub use wandering_trader::{TraderExt, WanderingTrader};
pub use witch::Witch;
pub use spellcaster::{Evoker, Illusioner, Spell, SpellcasterUseSpellGoal};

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
        "minecraft:evoker" => &Evoker,
        "minecraft:illusioner" => &Illusioner,
        "minecraft:pillager" => &Pillager,
        "minecraft:ravager" => &Ravager,
        "minecraft:vindicator" => &Vindicator,
        "minecraft:wandering_trader" => &WanderingTrader,
        "minecraft:witch" => &Witch,
        "minecraft:silverfish" => &Silverfish,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:cow",
    "minecraft:evoker",
    "minecraft:illusioner",
    "minecraft:pillager",
    "minecraft:ravager",
    "minecraft:silverfish",
    "minecraft:vindicator",
    "minecraft:wandering_trader",
    "minecraft:witch",
];
