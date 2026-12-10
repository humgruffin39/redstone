//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod bat;
mod cow;
mod endermite;
mod phantom;
mod silverfish;
mod vex;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use bat::{Bat, BatExt};
pub use cow::Cow;
pub use endermite::{ENDERMITE_MAX_LIFE, Endermite, EndermiteExt};
pub use phantom::{AttackPhase, Phantom, PhantomExt};
pub use silverfish::Silverfish;
pub use vex::{Vex, VexExt};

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
        "minecraft:bat" => &Bat,
        "minecraft:cow" => &Cow,
        "minecraft:endermite" => &Endermite,
        "minecraft:phantom" => &Phantom,
        "minecraft:silverfish" => &Silverfish,
        "minecraft:vex" => &Vex,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:bat",
    "minecraft:cow",
    "minecraft:endermite",
    "minecraft:phantom",
    "minecraft:silverfish",
    "minecraft:vex",
];
