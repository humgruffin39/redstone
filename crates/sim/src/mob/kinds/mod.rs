//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod bat;
mod cow;
mod dragon;
mod endermite;
mod phantom;
mod shulker;
mod silverfish;
mod vex;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use bat::{Bat, BatExt};
pub use cow::Cow;
pub use dragon::{DragonExt, DragonPhase, EnderDragon, Part as DragonPart};
pub use endermite::{ENDERMITE_MAX_LIFE, Endermite, EndermiteExt};
pub use phantom::{AttackPhase, Phantom, PhantomExt};
pub use shulker::{Shulker, ShulkerExt, progress_aabb, progress_delta_aabb};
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
        "minecraft:ender_dragon" => &EnderDragon,
        "minecraft:endermite" => &Endermite,
        "minecraft:phantom" => &Phantom,
        "minecraft:shulker" => &Shulker,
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
    "minecraft:ender_dragon",
    "minecraft:endermite",
    "minecraft:phantom",
    "minecraft:shulker",
    "minecraft:silverfish",
    "minecraft:vex",
];
