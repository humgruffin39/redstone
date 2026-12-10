//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod blaze;
mod cow;
mod cube;
mod ghast;
mod guardian;
mod happy_ghast;
mod silverfish;
mod spider;
mod squid;
mod sulfur_cube;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use blaze::{Blaze, BlazeExt};
pub use cow::Cow;
pub use cube::{CubeExt, CubeType, MagmaCube, Slime};
pub use ghast::{Ghast, GhastExt};
pub use guardian::{ElderGuardian, Guardian, GuardianExt};
pub use happy_ghast::{HappyGhast, HappyGhastExt};
pub use silverfish::Silverfish;
pub use spider::{CaveSpider, Spider, SpiderExt};
pub use squid::{GlowSquid, Squid, SquidExt};
pub use sulfur_cube::{SulfurCube, SulfurState};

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
        "minecraft:blaze" => &Blaze,
        "minecraft:cave_spider" => &CaveSpider,
        "minecraft:cow" => &Cow,
        "minecraft:elder_guardian" => &ElderGuardian,
        "minecraft:ghast" => &Ghast,
        "minecraft:glow_squid" => &GlowSquid,
        "minecraft:guardian" => &Guardian,
        "minecraft:happy_ghast" => &HappyGhast,
        "minecraft:magma_cube" => &MagmaCube,
        "minecraft:silverfish" => &Silverfish,
        "minecraft:slime" => &Slime,
        "minecraft:spider" => &Spider,
        "minecraft:squid" => &Squid,
        "minecraft:sulfur_cube" => &SulfurCube,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:blaze",
    "minecraft:cave_spider",
    "minecraft:cow",
    "minecraft:elder_guardian",
    "minecraft:ghast",
    "minecraft:glow_squid",
    "minecraft:guardian",
    "minecraft:happy_ghast",
    "minecraft:magma_cube",
    "minecraft:silverfish",
    "minecraft:slime",
    "minecraft:spider",
    "minecraft:squid",
    "minecraft:sulfur_cube",
];
