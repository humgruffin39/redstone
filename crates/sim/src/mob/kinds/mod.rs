//! The mob types whose AI is copied, one file each, and the registry that finds a type's kind.
//!
//! To add a type: write `kinds/<family>.rs` with a unit struct implementing
//! [`MobKind`](super::MobKind), add `mod <family>;` here and one line to [`kind_of`].

mod armadillo;
mod bat;
mod bee;
mod blaze;
mod breeze;
mod chicken;
mod copper_golem;
mod cow;
mod creaking;
mod creeper;
mod cube;
mod dolphin;
mod dragon;
mod enderman;
mod endermite;
mod farm_util;
mod feline;
pub(crate) mod fish;
pub(crate) mod fox;
mod ghast;
mod golems;
mod guardian;
mod happy_ghast;
mod horse;
mod illager;
mod mooshroom;
mod nautilus;
mod warden;
mod panda;
mod parrot;
mod phantom;
mod pig;
mod hoglin;
mod piglin;
mod polar_bear;
mod strider;
mod goat;
mod frog;
mod axolotl;
mod sniffer;
mod allay;
mod rabbit;
mod raider;
mod ravager;
mod sheep;
mod shulker;
mod silverfish;
mod skeleton;
mod spellcaster;
mod spider;
mod squid;
mod sulfur_cube;
mod tamable;
mod turtle;
mod vex;
pub mod villager;
mod wandering_trader;
mod witch;
mod wither;
mod wolf;
mod zombie;

pub use armadillo::{Armadillo, ArmadilloExt, ArmadilloState};
pub use bat::{Bat, BatExt};
pub(crate) use bee::attracts_bees;
pub use blaze::{Blaze, BlazeExt};
pub use cow::{Cow, CowExt};
pub(crate) use cow::COW_SOUND_VARIANTS;
pub use cube::{CubeExt, CubeType, MagmaCube, Slime};
pub use dragon::{DragonExt, DragonPhase, EnderDragon, Part as DragonPart};
pub use endermite::{ENDERMITE_MAX_LIFE, Endermite, EndermiteExt};
pub use ghast::{Ghast, GhastExt};
pub use guardian::{ElderGuardian, Guardian, GuardianExt};
pub use happy_ghast::{HappyGhast, HappyGhastExt};
pub use phantom::{AttackPhase, Phantom, PhantomExt};
pub use shulker::{Shulker, ShulkerExt, progress_aabb, progress_delta_aabb};
pub use dolphin::{Dolphin, DolphinExt};
pub use fish::{
    DYE_COLORS, Fish, FishExt, FishType, SalmonVariant, TROPICAL_PATTERNS, common_tropical_variant,
    pack_tropical_variant, tropical_colors, tropical_pattern,
};
pub use horse::{
    Equine, EquineType, HORSE_MARKINGS, HORSE_VARIANTS, HorseExt, LLAMA_VARIANTS, LlamaAttackWolfGoal,
    LlamaHurtByTargetGoal, SkeletonTrapGoal, TraderLlamaDefendWanderingTraderGoal, create_offspring_attribute,
};
pub use silverfish::Silverfish;
pub use spider::{CaveSpider, Spider, SpiderExt};
pub use squid::{GlowSquid, Squid, SquidExt};
pub use sulfur_cube::{SulfurCube, SulfurState};
pub use vex::{Vex, VexExt};
pub use villager::{Villager, VillagerExt};
pub use skeleton::{Bogged, Parched, Skeleton, SkeletonExt, Stray, WitherSkeleton};
pub use zombie::{
    ConversionTracker, Drowned, Frostbite, Giant, Husk, PROFESSIONS, SpearUseGoal, Variant as ZombieVariant, Zombie,
    ZombieExt, ZombieGroupData, variant_of as zombie_variant_of,
    ZombieVillager, ZombifiedPiglin,
};
pub use illager::{Pillager, Vindicator};
pub use raider::RaiderExt;
pub(crate) use raider::is_enemy;
pub(crate) use raider::ominous_banner;
pub use ravager::Ravager;
pub use wandering_trader::{TraderExt, WanderingTrader};
pub use witch::Witch;
pub use creeper::{Creeper, CreeperExt, SwellGoal};
pub use enderman::{Enderman, EndermanExt, EndermanLookForPlayerGoal};
pub use golems::{GolemExt, IronGolem, SnowGolem};
pub use wither::{Wither, WitherExt};
pub use bee::{Bee, BeeExt, bee_ext};
pub(crate) use bee::{BeeRelease, nbt_pos};
pub use chicken::{Chicken, ChickenExt};
pub(crate) use chicken::CHICKEN_SOUND_VARIANTS;
pub use mooshroom::{Mooshroom, MooshroomExt};
pub use panda::{Gene, Panda, PandaExt};
pub use pig::{Pig, PigExt};
pub(crate) use pig::PIG_SOUND_VARIANTS;
pub use hoglin::{Hoglin, HoglinExt, HoglinSpecificSensor, Zoglin};
pub use piglin::{Piglin, PiglinBrute, PiglinBruteSpecificSensor, PiglinExt, PiglinSpecificSensor};
pub use polar_bear::{PolarBear, PolarBearExt};
pub use strider::{Strider, StriderExt};
pub use goat::{Goat, GoatExt};
pub use frog::{Frog, FrogExt, FrogPose};
pub use axolotl::{Axolotl, AxolotlExt};
pub use nautilus::{Nautilus, NautilusExt};
pub use warden::{AngerLevel, Warden, WardenExt, WardenPose};
pub use breeze::{Breeze, BreezeExt, BreezePose};
pub use copper_golem::{CopperGolem, CopperGolemExt, CopperGolemState, TransportItemsBetweenContainers, WEATHER_STATES};
pub(crate) use copper_golem::{copper_golem_has_container_open, drop_preserved_equipment};
pub use creaking::{Creaking, CreakingExt, Heart};
pub(crate) use warden::apply_darkness_around;
pub use sniffer::{Sniffer, SnifferExt, SnifferState};
pub use allay::{Allay, AllayExt};
pub use rabbit::{Rabbit, RabbitExt, RabbitVariant};
pub use sheep::{Sheep, SheepExt};
pub use turtle::{Turtle, TurtleExt};
pub use spellcaster::{Evoker, Illusioner, Spell, SpellcasterUseSpellGoal};
pub use feline::{
    Cat, CatRelaxOnOwnerGoal, CatTemptGoal, FelineAvoidEntityGoal, FelineExt, Ocelot, OcelotTemptGoal, feline_ext,
};
pub use fox::{Fox, FoxExt, fox_ext};
pub use parrot::{PARROT_VARIANTS, Parrot, ParrotExt, ParrotWanderGoal, ShoulderParrot, parrot_ext};
pub use tamable::TamableAnimalPanicGoal;
pub(crate) use armadillo::switch_to_state as armadillo_switch_to_state;
pub(crate) use axolotl::VARIANTS as AXOLOTL_VARIANTS;
pub(crate) use feline::{CAT_SOUND_VARIANTS, CAT_VARIANTS};
pub(crate) use frog::tadpole_set_age;
pub(crate) use wolf::WOLF_SOUND_VARIANTS;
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
        "minecraft:bat" => &Bat,
        "minecraft:blaze" => &Blaze,
        "minecraft:bogged" => &Bogged,
        "minecraft:cat" => &Cat,
        "minecraft:cave_spider" => &CaveSpider,
        "minecraft:cod" => &fish::COD,
        "minecraft:cow" => &Cow,
        "minecraft:dolphin" => &Dolphin,
        "minecraft:camel" => &Equine(EquineType::Camel),
        "minecraft:camel_husk" => &Equine(EquineType::CamelHusk),
        "minecraft:donkey" => &Equine(EquineType::Donkey),
        "minecraft:drowned" => &Drowned,
        "minecraft:elder_guardian" => &ElderGuardian,
        "minecraft:ender_dragon" => &EnderDragon,
        "minecraft:endermite" => &Endermite,
        "minecraft:evoker" => &Evoker,
        "minecraft:fox" => &Fox,
        "minecraft:ghast" => &Ghast,
        "minecraft:giant" => &Giant,
        "minecraft:glow_squid" => &GlowSquid,
        "minecraft:guardian" => &Guardian,
        "minecraft:happy_ghast" => &HappyGhast,
        "minecraft:horse" => &Equine(EquineType::Horse),
        "minecraft:frostbite" => &Frostbite,
        "minecraft:husk" => &Husk,
        "minecraft:illusioner" => &Illusioner,
        "minecraft:llama" => &Equine(EquineType::Llama),
        "minecraft:magma_cube" => &MagmaCube,
        "minecraft:mule" => &Equine(EquineType::Mule),
        "minecraft:ocelot" => &Ocelot,
        "minecraft:parched" => &Parched,
        "minecraft:parrot" => &Parrot,
        "minecraft:phantom" => &Phantom,
        "minecraft:pillager" => &Pillager,
        "minecraft:pufferfish" => &fish::PUFFERFISH,
        "minecraft:ravager" => &Ravager,
        "minecraft:salmon" => &fish::SALMON,
        "minecraft:shulker" => &Shulker,
        "minecraft:silverfish" => &Silverfish,
        "minecraft:skeleton" => &Skeleton,
        "minecraft:skeleton_horse" => &Equine(EquineType::SkeletonHorse),
        "minecraft:slime" => &Slime,
        "minecraft:spider" => &Spider,
        "minecraft:squid" => &Squid,
        "minecraft:stray" => &Stray,
        "minecraft:sulfur_cube" => &SulfurCube,
        "minecraft:trader_llama" => &Equine(EquineType::TraderLlama),
        "minecraft:tropical_fish" => &fish::TROPICAL_FISH,
        "minecraft:vex" => &Vex,
        "minecraft:villager" => &Villager,
        "minecraft:vindicator" => &Vindicator,
        "minecraft:wandering_trader" => &WanderingTrader,
        "minecraft:witch" => &Witch,
        "minecraft:wither_skeleton" => &WitherSkeleton,
        "minecraft:wolf" => &Wolf,
        "minecraft:zombie" => &Zombie,
        "minecraft:zombie_horse" => &Equine(EquineType::ZombieHorse),
        "minecraft:zombie_villager" => &ZombieVillager,
        "minecraft:zombified_piglin" => &ZombifiedPiglin,
        "minecraft:creeper" => &Creeper,
        "minecraft:enderman" => &Enderman,
        "minecraft:iron_golem" => &IronGolem,
        "minecraft:snow_golem" => &SnowGolem,
        "minecraft:wither" => &Wither,
        "minecraft:bee" => &Bee,
        "minecraft:chicken" => &Chicken,
        "minecraft:mooshroom" => &Mooshroom,
        "minecraft:panda" => &Panda,
        "minecraft:pig" => &Pig,
        "minecraft:polar_bear" => &PolarBear,
        "minecraft:hoglin" => &Hoglin,
        "minecraft:zoglin" => &Zoglin,
        "minecraft:piglin" => &Piglin,
        "minecraft:piglin_brute" => &PiglinBrute,
        "minecraft:strider" => &Strider,
        "minecraft:goat" => &Goat,
        "minecraft:frog" => &Frog,
        "minecraft:axolotl" => &Axolotl,
        "minecraft:sniffer" => &Sniffer,
        "minecraft:nautilus" => &Nautilus { zombie: false },
        "minecraft:zombie_nautilus" => &Nautilus { zombie: true },
        "minecraft:warden" => &Warden,
        "minecraft:breeze" => &Breeze,
        "minecraft:copper_golem" => &CopperGolem,
        "minecraft:creaking" => &Creaking,
        "minecraft:allay" => &Allay,
        "minecraft:tadpole" => &fish::TADPOLE,
        "minecraft:rabbit" => &Rabbit,
        "minecraft:sheep" => &Sheep,
        "minecraft:turtle" => &Turtle,
        _ => &Unported,
    }
}

/// The ids of the types [`kind_of`] knows, for the coverage report.
pub const COPIED: &[&str] = &[
    "minecraft:armadillo",
    "minecraft:bat",
    "minecraft:blaze",
    "minecraft:bogged",
    "minecraft:breeze",
    "minecraft:camel",
    "minecraft:camel_husk",
    "minecraft:cat",
    "minecraft:cave_spider",
    "minecraft:cod",
    "minecraft:copper_golem",
    "minecraft:cow",
    "minecraft:creaking",
    "minecraft:dolphin",
    "minecraft:donkey",
    "minecraft:drowned",
    "minecraft:elder_guardian",
    "minecraft:ender_dragon",
    "minecraft:endermite",
    "minecraft:evoker",
    "minecraft:fox",
    "minecraft:frostbite",
    "minecraft:ghast",
    "minecraft:giant",
    "minecraft:glow_squid",
    "minecraft:guardian",
    "minecraft:happy_ghast",
    "minecraft:horse",
    "minecraft:husk",
    "minecraft:illusioner",
    "minecraft:llama",
    "minecraft:magma_cube",
    "minecraft:mule",
    "minecraft:ocelot",
    "minecraft:parched",
    "minecraft:parrot",
    "minecraft:phantom",
    "minecraft:pillager",
    "minecraft:pufferfish",
    "minecraft:ravager",
    "minecraft:salmon",
    "minecraft:shulker",
    "minecraft:silverfish",
    "minecraft:skeleton",
    "minecraft:skeleton_horse",
    "minecraft:slime",
    "minecraft:spider",
    "minecraft:squid",
    "minecraft:stray",
    "minecraft:sulfur_cube",
    "minecraft:trader_llama",
    "minecraft:tropical_fish",
    "minecraft:vex",
    "minecraft:villager",
    "minecraft:vindicator",
    "minecraft:wandering_trader",
    "minecraft:witch",
    "minecraft:wither_skeleton",
    "minecraft:wolf",
    "minecraft:zombie",
    "minecraft:zombie_horse",
    "minecraft:zombie_villager",
    "minecraft:zombified_piglin",
    "minecraft:creeper",
    "minecraft:enderman",
    "minecraft:iron_golem",
    "minecraft:snow_golem",
    "minecraft:wither",
    "minecraft:bee",
    "minecraft:chicken",
    "minecraft:mooshroom",
    "minecraft:panda",
    "minecraft:pig",
    "minecraft:polar_bear",
    "minecraft:hoglin",
    "minecraft:zoglin",
    "minecraft:piglin",
    "minecraft:piglin_brute",
    "minecraft:strider",
    "minecraft:goat",
    "minecraft:frog",
    "minecraft:axolotl",
    "minecraft:sniffer",
    "minecraft:nautilus",
    "minecraft:zombie_nautilus",
    "minecraft:warden",
    "minecraft:allay",
    "minecraft:tadpole",
    "minecraft:rabbit",
    "minecraft:sheep",
    "minecraft:turtle",
];

/// The slot of an item a mount wears on its body or as a saddle, all of which shears take off
/// (`Equippable.canBeSheared`).
pub(crate) fn mount_equippable_slot(sim: &crate::Sim, st: &crate::world::Stack) -> Option<crate::Slot> {
    horse::equippable(sim, st).map(|e| e.0)
}

/// A world of the bench's game data, for the tests of the kinds.
#[cfg(test)]
fn test_sim() -> crate::Sim {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
    let rules = crate::Rules::detect(&data);
    let mut sim = crate::Sim::new(data, rules);
    sim.seed(1);
    sim
}
