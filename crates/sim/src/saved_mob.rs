//! `addAdditionalSaveData` and `readAdditionalSaveData` of each type of mob, beyond `Mob`,
//! `AgeableMob` and what `saved.rs` and `load.rs` write out themselves.

use crate::Sim;
use crate::load::{Input, Map};
use crate::mob::kinds::villager::{Profession, VillagerData, inventory_nbt, offers_nbt};
use crate::mob::kinds::*;
use crate::saved::{block_pos, flag};
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// One type of field, as `ValueOutput` puts it and `ValueInput` gets it with a default.
macro_rules! kind {
    ($name:ident, $t:ty, $put:expr, $get:expr) => {
        mod $name {
            use super::*;
            pub(super) fn put(v: &$t) -> Option<Nbt> {
                let f: fn(&$t) -> Option<Nbt> = $put;
                f(v)
            }
            pub(super) fn get(input: &Input, key: &str, or: $t) -> $t {
                let f: fn(&Input, &str, $t) -> $t = $get;
                f(input, key, or)
            }
        }
    };
}

kind!(boolean, bool, |v| Some(flag(*v)), |i, k, or| i.flag_or(k, or));
kind!(int, i32, |v| Some(Nbt::Int(*v)), |i, k, or| i.int_or(k, or));
kind!(byte, i32, |v| Some(Nbt::Byte(*v as i8)), |i, k, or| i.byte_or(k, or as i8));
kind!(long, i64, |v| Some(Nbt::Long(*v)), |i, k, or| i.long(k).unwrap_or(or));
kind!(float, f32, |v| Some(rdk_core::nbt::float(*v)), |i, k, or| i.float_or(k, or));
// `storeNullable` with `BlockPos.CODEC`.
kind!(pos, Option<Pos>, |v| v.map(block_pos), |i, k, or| i.block_pos(k).or(or));

/// The fields that are saved and loaded as they are. The expression is what loading leaves without
/// the key.
macro_rules! plain {
    ($($ext:ident $class:literal { $($key:literal $kind:ident $($field:ident).+ = $or:expr;)* })*) => {
        /// To check against the classes of the game data.
        #[cfg(test)]
        const PLAIN: &[&str] = &[$($class),*];

        impl Sim {
            fn saved_plain(&self, j: usize, out: &mut Vec<(&'static str, Nbt)>) {
                $(if self.entity_is_class(j, $class) && let Some(x) = self.mob_ext::<$ext>(j) {
                    $(out.extend($kind::put(&x.$($field).+).map(|v| ($key, v)));)*
                })*
            }

            fn read_plain(&mut self, i: usize, input: &Input, read: &mut Vec<&'static str>) {
                $(if self.entity_is_class(i, $class) && let Some(x) = self.mob_ext_mut::<$ext>(i) {
                    $(x.$($field).+ = $kind::get(input, $key, $or);)*
                    read.extend([$($key),*]);
                })*
            }
        }
    };
}

plain! {
    AxolotlExt "Axolotl" { "FromBucket" boolean from_bucket = false; }
    BeeExt "Bee" {
        "hive_pos" pos hive_pos = None;
        "flower_pos" pos saved_flower = None;
        "TicksSincePollination" int ticks_without_nectar = 0;
        "CannotEnterHiveTicks" int stay_out_of_hive = 0;
        "CropsGrownSincePollination" int crops_grown = 0;
    }
    HorseExt "Camel" { "LastPoseTick" long camel_pose_tick = 0; }
    ChickenExt "Chicken" { "IsChickenJockey" boolean chicken_jockey = false; }
    DolphinExt "Dolphin" { "GotFish" boolean got_fish = false; "Moistness" int moistness = 2400; }
    HorseExt "AbstractHorse" {
        "EatingHaystack" boolean eating = false;
        "Bred" boolean bred = false;
        "Temper" int temper = 0;
        "Tame" boolean tamed = false;
    }
    HorseExt "Horse" { "Variant" int variant = 0; }
    HorseExt "SkeletonHorse" { "SkeletonTrapTime" int trap_time = 0; }
    HorseExt "TraderLlama" { "DespawnDelay" int despawn_delay = 47999; }
    FishExt "AbstractFish" { "FromBucket" boolean from_bucket = false; }
    FishExt "Tadpole" { "AgeLocked" boolean age_locked = false; }
    GoatExt "Goat" {
        "IsScreamingGoat" boolean screaming = false;
        "HasLeftHorn" boolean left_horn = true;
        "HasRightHorn" boolean right_horn = true;
    }
    HappyGhastExt "HappyGhast" { "still_timeout" int still_timeout = 0; }
    CopperGolemExt "CopperGolem" { "next_weather_age" long next_weathering_tick = -1; }
    GolemExt "IronGolem" { "PlayerCreated" boolean player_created = false; }
    GolemExt "SnowGolem" { "Pumpkin" boolean pumpkin = true; }
    RabbitExt "Rabbit" { "MoreCarrotTicks" int more_carrot_ticks = 0; }
    SquidExt "GlowSquid" { "DarkTicksRemaining" int dark_ticks = 0; }
    TurtleExt "Turtle" { "has_egg" boolean has_egg = false; }
    DragonExt "EnderDragon" {
        "DragonDeathTime" int death_time = 0;
        "sitting_damage_received" float sitting_damage = 0.0;
    }
    WitherExt "WitherBoss" { "Invul" int invulnerable_ticks = 0; }
    EndermiteExt "Endermite" { "Lifetime" int life = 0; }
    RaiderExt "PatrollingMonster" {
        "patrol_target" pos patrol_target = None;
        "PatrolLeader" boolean patrol_leader = false;
        "Patrolling" boolean patrolling = false;
    }
    RaiderExt "Raider" { "Wave" int wave = 0; "CanJoinRaid" boolean can_join_raid = false; }
    RaiderExt "Ravager" {
        "AttackTick" int attack_tick = 0;
        "StunTick" int stunned_tick = 0;
        "RoarTick" int roar_tick = 0;
    }
    RaiderExt "SpellcasterIllager" { "SpellTicks" int spell_ticks = 0; }
    PhantomExt "Phantom" { "anchor_pos" pos anchor = None; }
    ShulkerExt "Shulker" { "Peek" byte peek = 0; }
    VexExt "Vex" { "bound_pos" pos bound_origin = None; }
    CubeExt "AbstractCubeMob" { "wasOnGround" boolean was_on_ground = false; }
    CubeExt "SulfurCube" {
        "pickup_timer" int sulfur.pickup_timer = 0;
        "from_bucket" boolean sulfur.from_bucket = false;
        "fuse" int sulfur.fuse = -1;
    }
    HoglinExt "Hoglin" {
        "IsImmuneToZombification" boolean immune_to_zombification = false;
        "TimeInOverworld" int time_in_overworld = 0;
        "CannotBeHunted" boolean cannot_be_hunted = false;
    }
    PiglinExt "AbstractPiglin" {
        "IsImmuneToZombification" boolean immune_to_zombification = false;
        "TimeInOverworld" int time_in_overworld = 0;
    }
    PiglinExt "Piglin" { "CannotHunt" boolean cannot_hunt = false; }
    SkeletonExt "Bogged" { "sheared" boolean sheared = false; }
    VillagerExt "Villager" {
        "FoodLevel" byte food_level = 0;
        "Xp" int xp = 0;
        "LastRestock" long last_restock_game_time = 0;
        "LastGossipDecay" long last_gossip_decay_time = 0;
        "RestocksToday" int restocks_today = 0;
    }
    ZombieExt "ZombieVillager" { "Xp" int villager_xp = 0; }
    TraderExt "WanderingTrader" {
        "DespawnDelay" int despawn_delay = 0;
        "wander_target" pos wander_target = None;
    }
}

/// Keys that the game saves for a class, always or at times, and the simulator does not write.
const NOT_WRITTEN: &[(&str, &[&str])] = &[
    ("Mannequin", &["profile", "hidden_layers", "main_hand", "pose", "description", "hide_description"]),
    ("ArmorStand", &["Pose"]),
    ("AbstractArrow", &["SoundEvent"]),
    ("LargeFireball", &["Item"]),
    ("MinecartCommandBlock", &["TrackOutput", "LastOutput"]),
    ("Interaction", &["attack", "interaction"]),
    ("FallingBlockEntity", &["TileEntityData"]),
    (
        "Display",
        &[
            "transformation",
            "billboard",
            "interpolation_duration",
            "teleport_duration",
            "view_range",
            "shadow_radius",
            "shadow_strength",
            "brightness",
            "item_display",
            "line_width",
            "background",
            "text_opacity",
            "shadow",
            "see_through",
            "default_background",
            "alignment",
            "width",
            "height",
            "glow_color_override",
        ],
    ),
    (
        "Player",
        &[
            "SleepTimer",
            "XpP",
            "XpLevel",
            "XpTotal",
            "XpSeed",
            "Score",
            "abilities",
            "EnderItems",
            "LastDeathLocation",
            "ShoulderEntityLeft",
            "ShoulderEntityRight",
            "foodLevel",
            "foodTickTimer",
            "foodSaturationLevel",
            "foodExhaustionLevel",
            "last_explosion_impact_pos",
            "post_effects",
            "warden_spawn_tracker",
            "playerGameType",
            "previousPlayerGameType",
            "seenCredits",
            "entered_nether_pos",
            "RootVehicle",
            "respawn",
            "spawn_extra_particles_on_fall",
            "raid_omen_position",
            "ender_pearls",
            "recipeBook",
            "Dimension",
        ],
    ),
];

fn id(name: &str) -> Nbt {
    Nbt::String(if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") })
}

/// `Identifier.CODEC`: the id with its namespace.
fn full(name: &str) -> String {
    if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") }
}

const ARMADILLO_STATES: [(ArmadilloState, &str); 4] = [
    (ArmadilloState::Idle, "idle"),
    (ArmadilloState::Rolling, "rolling"),
    (ArmadilloState::Scared, "scared"),
    (ArmadilloState::Unrolling, "unrolling"),
];

const WOLF_VARIANTS: &[&str] = &[
    "minecraft:ashen",
    "minecraft:black",
    "minecraft:chestnut",
    "minecraft:pale",
    "minecraft:rusty",
    "minecraft:snowy",
    "minecraft:spotted",
    "minecraft:striped",
    "minecraft:woods",
];

/// `SuspiciousStewEffects.CODEC`.
fn stew_effects(v: &Nbt) -> Option<Vec<(&'static str, i32)>> {
    let Nbt::List(l) = v else { return None };
    let one = |v: &Nbt| {
        let Nbt::Compound(m) = v else { return None };
        let input = Input(m);
        Some((crate::living::effect_id(input.text("id")?)?, input.int_or("duration", 160)))
    };
    // A list codec keeps the entries it can read.
    Some(l.iter().filter_map(one).collect())
}

impl ConversionTracker {
    fn saved(&self, affliction: &'static str, conversion: &'static str, afflicted: bool) -> [(&'static str, Nbt); 2] {
        [
            (conversion, Nbt::Int(if self.converting { self.conversion_time } else { -1 })),
            (affliction, Nbt::Int(if afflicted { self.affliction_time } else { -1 })),
        ]
    }

    fn read(&mut self, input: &Input, affliction: &str, conversion: &str) {
        self.affliction_time = input.int_or(affliction, 0);
        self.converting = false;
        match input.int_or(conversion, -1) {
            -1 => {}
            time => self.start(time),
        }
    }
}

impl Sim {
    /// The keys that `m`, the data of entity `j`, lacks only because the simulator does not write
    /// them.
    pub(crate) fn unsaved_keys(&self, j: usize, m: &Map) -> Vec<&'static str> {
        let of = NOT_WRITTEN.iter().filter(|(class, _)| self.entity_is_class(j, class));
        of.flat_map(|(_, keys)| *keys).copied().filter(|k| !m.contains_key(*k)).collect()
    }

    /// `addAdditionalSaveData` of the type of mob `j`.
    pub(crate) fn saved_mob_type(&self, j: usize) -> Vec<(&'static str, Nbt)> {
        let mut out = Vec::new();
        self.saved_plain(j, &mut out);
        let is = |class: &str| self.entity_is_class(j, class);
        let mob = self.mob(j);
        // `NeutralMob.addPersistentAngerSaveData`.
        if ["Bee", "IronGolem", "PolarBear", "Wolf", "Enderman", "ZombifiedPiglin"].iter().any(|c| is(c)) {
            out.push(("anger_end_time", Nbt::Long(mob.anger_end_time)));
            out.extend(mob.anger_target.map(|u| ("angry_at", self.saved_uuid(u))));
        }
        if let Some(e) = self.mob_ext::<BatExt>(j) {
            out.push(("BatFlags", Nbt::Byte(e.resting as i8)));
        }
        if let Some(e) = self.mob_ext::<AllayExt>(j) {
            out.push(("DuplicationCooldown", Nbt::Long(e.duplication_cooldown)));
            out.push(("Inventory", inventory_nbt(&e.inventory)));
        }
        if let Some(e) = self.mob_ext::<ArmadilloExt>(j) {
            out.push(("scute_time", Nbt::Int(e.scute_time)));
            out.push(("state", Nbt::String(ARMADILLO_STATES[e.state as usize].1.into())));
        }
        if let Some(e) = self.mob_ext::<AxolotlExt>(j) {
            out.push(("Variant", Nbt::Int(e.variant as i32)));
        }
        if let Some(e) = self.mob_ext::<BeeExt>(j) {
            out.push(("HasNectar", flag(e.flags & 8 != 0)));
            out.push(("HasStung", flag(e.flags & 4 != 0)));
        }
        if let Some(e) = self.mob_ext::<ChickenExt>(j) {
            out.push(("EggLayTime", Nbt::Int(e.egg_time)));
            out.push(("variant", id(e.variant)));
            out.push(("sound_variant", id(e.sound_variant)));
        }
        if let Some(e) = self.mob_ext::<CowExt>(j) {
            out.push(("variant", id(e.variant)));
            out.push(("sound_variant", id(e.sound_variant)));
        }
        if let Some(e) = self.mob_ext::<NautilusExt>(j).filter(|_| is("ZombieNautilus")) {
            out.push(("variant", id(if e.warm { "warm" } else { "temperate" })));
        }
        if let Some(e) = self.mob_ext::<PigExt>(j) {
            out.push(("variant", id(e.variant)));
            out.push(("sound_variant", id(e.sound_variant)));
        }
        if let Some((boosting, time, total)) = self.boost_state(j) {
            // `ItemBasedSteering.save`.
            let steering =
                [("boosting", flag(boosting)), ("boost_time", Nbt::Int(time)), ("boost_time_total", Nbt::Int(total))];
            out.push(("item_based_steering", Nbt::Compound(steering.map(|(k, v)| (k.to_string(), v)).into())));
        }
        if let Some(e) = self.mob_ext::<FrogExt>(j) {
            out.push(("variant", id(e.variant)));
        }
        if let Some(e) = self.mob_ext::<MooshroomExt>(j) {
            out.push(("Type", Nbt::String(if e.brown { "brown" } else { "red" }.into())));
            if let Some(effects) = &e.stew_effects {
                // `SuspiciousStewEffects.CODEC` leaves out the default of 160 ticks.
                let one = |(name, ticks): &(&str, i32)| {
                    let mut m = Map::from([("id".to_string(), id(name))]);
                    if *ticks != 160 {
                        m.insert("duration".into(), Nbt::Int(*ticks));
                    }
                    Nbt::Compound(m)
                };
                out.push(("stew_effects", Nbt::List(effects.iter().map(one).collect())));
            }
        }
        if let Some(e) = self.mob_ext::<HorseExt>(j) {
            out.extend(mob.owner.map(|u| ("Owner", self.saved_uuid(u))));
            if is("AbstractChestedHorse") {
                out.push(("ChestedHorse", flag(e.chest)));
                if e.chest {
                    let items = e.inventory.iter().enumerate();
                    let items = items.filter_map(|(k, st)| Some(crate::cook::stack_nbt(st.as_ref()?, Some(k as i8))));
                    out.push(("Items", Nbt::List(items.collect())));
                }
            }
            if is("Llama") {
                out.push(("Variant", Nbt::Int(e.variant)));
                out.push(("Strength", Nbt::Int(e.strength)));
            }
            if is("SkeletonHorse") {
                out.push(("SkeletonTrap", flag(e.trap)));
            }
        }
        if let Some(e) = self.mob_ext::<FelineExt>(j) {
            if is("Cat") {
                out.push(("variant", id(e.variant)));
                out.push(("sound_variant", id(e.sound_variant)));
                out.push(("CollarColor", Nbt::Byte(crate::load::color_id(&e.collar) as i8)));
            } else {
                out.push(("Trusting", flag(e.trusting)));
            }
        }
        if let Some(e) = self.mob_ext::<WolfExt>(j) {
            out.push(("CollarColor", Nbt::Byte(crate::load::color_id(&e.collar) as i8)));
            out.push(("variant", id(e.variant)));
            out.push(("sound_variant", id(e.sound_variant)));
        }
        if let Some(e) = self.mob_ext::<FishExt>(j) {
            if is("Pufferfish") {
                out.push(("PuffState", Nbt::Int(e.puff_state)));
            }
            if is("Salmon") {
                out.push(("type", Nbt::String(e.salmon_variant.name().into())));
            }
            if is("Tadpole") {
                out.push(("Age", Nbt::Int(e.age)));
            }
            if is("TropicalFish") {
                out.push(("Variant", Nbt::Int(e.tropical_variant)));
            }
        }
        if let Some(e) = self.mob_ext::<FoxExt>(j) {
            let trusted = e.trusted.iter().flatten().map(|u| self.saved_uuid(*u));
            out.push(("Trusted", Nbt::List(trusted.collect())));
            out.push(("Sleeping", flag(e.flags & 32 != 0)));
            out.push(("Type", Nbt::String(e.variant.into())));
            out.push(("Sitting", flag(e.flags & 1 != 0)));
            out.push(("Crouching", flag(e.flags & 4 != 0)));
        }
        if let Some(e) = self.mob_ext::<CopperGolemExt>(j) {
            out.push(("weather_state", Nbt::String(WEATHER_STATES[e.weather].into())));
        }
        if let Some(e) = self.mob_ext::<PandaExt>(j) {
            out.push(("MainGene", Nbt::String(e.main_gene.name().into())));
            out.push(("HiddenGene", Nbt::String(e.hidden_gene.name().into())));
        }
        if let Some(e) = self.mob_ext::<ParrotExt>(j) {
            out.push(("Variant", Nbt::Int(e.variant as i32)));
        }
        if let Some(e) = self.mob_ext::<RabbitExt>(j) {
            // `Rabbit.Variant.LEGACY_CODEC`.
            let k = if e.variant == RabbitVariant::Evil { 99 } else { e.variant as i32 };
            out.push(("RabbitType", Nbt::Int(k)));
        }
        if let Some(e) = self.mob_ext::<TurtleExt>(j) {
            out.push(("home_pos", block_pos(e.home_pos)));
        }
        if let Some(e) = self.mob_ext::<CreakingExt>(j) {
            out.extend(e.home.map(|p| ("home_pos", block_pos(p))));
        }
        if let Some(e) = self.mob_ext::<DragonExt>(j) {
            // `EnderDragonPhase.getId` follows the order the phases are made in.
            out.push(("DragonPhase", Nbt::Int(e.phase as i32)));
        }
        if let Some(e) = self.mob_ext::<EndermanExt>(j) {
            out.extend(e.carried.map(|s| ("carriedBlockState", self.saved_state(s))));
        }
        if let Some(e) = self.mob_ext::<PhantomExt>(j) {
            out.push(("size", Nbt::Int(e.size)));
        }
        if let Some(e) = self.mob_ext::<ShulkerExt>(j) {
            out.push(("AttachFace", Nbt::Byte(e.attach as i8)));
            out.push(("Color", Nbt::Byte(e.color as i8)));
        }
        if let Some(e) = self.mob_ext::<VexExt>(j) {
            if e.has_limited_life {
                out.push(("life_ticks", Nbt::Int(e.limited_life_ticks)));
            }
            out.extend(e.owner.map(|u| ("owner", self.saved_uuid(u))));
        }
        out.extend(mob.vibration.as_ref().map(|l| ("listener", self.saved_listening(l))));
        if let Some(e) = self.mob_ext::<WardenExt>(j) {
            // `AngerManagement.codec`: the suspects in their order, then those known by UUID.
            let suspects = e.suspects.iter().filter_map(|u| e.anger.iter().find(|a| a.0 == *u));
            let one = |(u, anger): &(u64, i32)| {
                Nbt::Compound(Map::from([("uuid".into(), self.saved_uuid(*u)), ("anger".into(), Nbt::Int(*anger))]))
            };
            let suspects: Vec<Nbt> = suspects.chain(&e.by_uuid).map(one).collect();
            // `lenientOptionalFieldOf` leaves out an empty list.
            let suspects = (!suspects.is_empty()).then(|| ("suspects".to_string(), Nbt::List(suspects)));
            out.push(("anger", Nbt::Compound(suspects.into_iter().collect())));
        }
        if let Some(e) = self.mob_ext::<RaiderExt>(j) {
            out.extend(e.raid.and_then(|k| self.raid_id(k)).map(|id| ("RaidId", Nbt::Int(id))));
        }
        // `ConversionTracker.addAdditionalSaveData`.
        if is("Skeleton")
            && let Some(e) = self.mob_ext::<SkeletonExt>(j)
        {
            let freezes = self.freezes_in_powder_snow(j);
            out.extend(e.freezing.saved("FreezingTime", "StrayConversionTime", freezes));
        }
        if let Some(e) = self.mob_ext::<ZombieExt>(j) {
            out.push(("CanBreakDoors", flag(e.can_break_doors)));
            let v = zombie_variant_of(self, j);
            if v.is_some_and(|v| v.drowns_into().is_some()) {
                out.extend(e.drowning.saved("InWaterTime", "DrownedConversionTime", self.entities[j].eye_in_water));
            }
            if v.is_some_and(|v| v.freezes_into().is_some()) {
                out.extend(e.freezing.saved("FreezingTime", "FrostbiteConversionTime", self.freezes_in_powder_snow(j)));
            }
            if is("ZombieVillager") {
                out.push(("VillagerDataFinalized", flag(e.villager_data_finalized)));
                let t = if e.villager_converting { e.villager_conversion_time } else { -1 };
                out.push(("ConversionTime", Nbt::Int(t)));
                out.extend(e.conversion_starter.map(|u| ("ConversionPlayer", self.saved_uuid(u))));
                out.extend(e.trade_offers.as_ref().map(|o| ("Offers", offers_nbt(o))));
                out.extend(e.gossips.as_ref().map(|g| ("Gossips", self.gossips_nbt(g))));
            }
        }
        if let Some(e) = self.mob_ext::<VillagerExt>(j) {
            out.push(("VillagerDataFinalized", flag(e.finalized)));
            out.extend(e.offers.as_ref().map(|o| ("Offers", offers_nbt(o))));
            out.push(("Gossips", self.gossips_nbt(&e.gossips)));
            out.push(("Inventory", inventory_nbt(&e.inventory)));
        }
        if let Some(e) = self.mob_ext::<TraderExt>(j) {
            out.extend(e.offers.as_ref().map(|o| ("Offers", offers_nbt(o))));
            out.push(("Inventory", inventory_nbt(&e.inventory)));
        }
        if let Some(e) = self.mob_ext::<PiglinExt>(j).filter(|_| is("Piglin")) {
            out.push(("Inventory", inventory_nbt(&e.inventory)));
        }
        if let Some(e) = self.mob_ext::<RaiderExt>(j).filter(|_| is("Pillager")) {
            out.push(("Inventory", inventory_nbt(&e.inventory)));
        }
        out
    }

    /// `readAdditionalSaveData` of the type of mob `i`. Returns the keys read; the loader notes the
    /// rest.
    pub(crate) fn read_mob_type(&mut self, i: usize, m: &Map) -> Vec<&'static str> {
        let input = Input(m);
        let mut read = Vec::new();
        self.read_plain(i, &input, &mut read);
        // `NeutralMob.readPersistentAngerSaveData`, which also targets the one it is angry at.
        if ["Bee", "IronGolem", "PolarBear", "Wolf", "Enderman", "ZombifiedPiglin"]
            .iter()
            .any(|c| self.entity_is_class(i, c))
        {
            let target = m.get("angry_at").and_then(|v| self.entity_by_uuid(v));
            let end =
                input.long("anger_end_time").or_else(|| input.number("AngerTime").map(|t| self.time as i64 + t as i64));
            let mob = self.mob_mut(i);
            mob.anger_end_time = end.unwrap_or(-1);
            mob.anger_target = target;
            let target = target.and_then(|u| self.meet(u)).filter(|&t| self.is_living(t));
            self.mob_set_target(i, target);
            read.extend(["anger_end_time", "angry_at", "AngerTime"]);
        }
        if let Some(e) = self.mob_ext_mut::<BeeExt>(i) {
            e.flags = e.flags & !12 | (input.flag("HasNectar") as u8) << 3 | (input.flag("HasStung") as u8) << 2;
            read.extend(["HasNectar", "HasStung"]);
        }
        if let Some(e) = self.mob_ext_mut::<BatExt>(i) {
            e.resting = input.byte_or("BatFlags", 0) & 1 != 0;
            read.push("BatFlags");
        }
        if let Some(e) = self.mob_ext_mut::<AllayExt>(i) {
            e.duplication_cooldown = input.int_or("DuplicationCooldown", 0) as i64;
            read.push("DuplicationCooldown");
        }
        if let Some(e) = self.mob_ext_mut::<ArmadilloExt>(i) {
            e.scute_time = input.int_or("scute_time", e.scute_time);
            read.push("scute_time");
        }
        if let Some(e) = self.mob_ext_mut::<ChickenExt>(i) {
            e.egg_time = input.int_or("EggLayTime", e.egg_time);
            read.push("EggLayTime");
        }
        if let Some(e) = self.mob_ext_mut::<PandaExt>(i) {
            let gene = |k: &str| input.text(k).and_then(Gene::parse).unwrap_or(Gene::Normal);
            (e.main_gene, e.hidden_gene) = (gene("MainGene"), gene("HiddenGene"));
            read.extend(["MainGene", "HiddenGene"]);
        }
        if let Some(e) = self.mob_ext_mut::<CopperGolemExt>(i) {
            let state = input.text("weather_state").and_then(|s| WEATHER_STATES.iter().position(|w| *w == s));
            e.weather = state.unwrap_or(0);
            read.push("weather_state");
        }
        if let Some(e) = self.mob_ext_mut::<ShulkerExt>(i) {
            // `Direction.LEGACY_ID_CODEC`, which is down when the key is missing.
            e.attach = Dir::from_index((input.int_or("AttachFace", 0) as i8 % 6).unsigned_abs() as usize);
            e.color = input.byte_or("Color", 16) as u8;
            read.extend(["AttachFace", "Color"]);
        }
        if self.entity_is_class(i, "Enderman") {
            let air = self.air();
            let state = m.get("carriedBlockState").and_then(|v| self.state_from_nbt(v)).filter(|s| *s != air);
            if let Some(e) = self.mob_ext_mut::<EndermanExt>(i) {
                e.carried = state;
            }
            read.push("carriedBlockState");
        }
        if self.entity_is_class(i, "Vex") {
            let owner = m.get("owner").and_then(|v| self.entity_by_uuid(v));
            if let Some(e) = self.mob_ext_mut::<VexExt>(i) {
                e.owner = owner;
                let life = input.number("life_ticks");
                e.has_limited_life = life.is_some();
                e.limited_life_ticks = life.map_or(e.limited_life_ticks, |t| t as i32);
            }
            read.extend(["owner", "life_ticks"]);
        }
        if self.entity_is_class(i, "Phantom") {
            let uid = self.entities[i].uid;
            self.phantom_set_size(uid, input.int_or("size", 0));
            read.push("size");
        }
        if self.entity_is_class(i, "Turtle") {
            // Without the key it is `blockPosition()`, which here is still the saved place.
            let here = input.numbers::<3>("Pos").unwrap_or([0.0; 3]).map(|v| v.floor() as i32);
            if let Some(e) = self.mob_ext_mut::<TurtleExt>(i) {
                e.home_pos = input.block_pos("home_pos").unwrap_or(Pos::new(here[0], here[1], here[2]));
            }
        }
        if self.entity_is_class(i, "Creaking")
            && let Some(home) = input.block_pos("home_pos")
        {
            self.creaking_set_transient(i, home);
        }
        if self.entity_is_class(i, "AbstractHorse") {
            self.mob_mut(i).owner = m.get("Owner").and_then(|v| self.entity_by_uuid(v));
            read.push("Owner");
        }
        self.read_looks(i, &input, &mut read);
        self.read_conversion(i, &input, &mut read);
        self.read_trader(i, &input, &mut read);
        if self.mob(i).vibration.is_some() {
            let listener = input.0.get("listener").map(|v| Map::from([("listener".to_string(), v.clone())]));
            let listener = listener.map(|m| self.load_listening(&Nbt::Compound(m)));
            self.mob_mut(i).vibration = Some(listener.unwrap_or_default());
            read.push("listener");
        }
        if self.mob_ext::<WardenExt>(i).is_some() {
            let one = |v: &Nbt| {
                let Nbt::Compound(m) = v else { return None };
                let anger = Input(m).int("anger").filter(|n| *n >= 0)?;
                Some((self.entity_by_uuid(m.get("uuid")?)?, anger))
            };
            let anger = match input.0.get("anger") {
                Some(Nbt::Compound(m)) => match m.get("suspects") {
                    Some(Nbt::List(l)) => l.iter().filter_map(one).collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            self.load_warden_anger(i, anger);
            read.push("anger");
        }
        if self.mob_ext::<DragonExt>(i).is_some()
            && let Some(id) = input.int("DragonPhase")
        {
            self.dragon_load_phase(i, id);
            read.push("DragonPhase");
        }
        if self.mob_ext::<RaiderExt>(i).is_some()
            && let Some(id) = input.int("RaidId")
        {
            self.raid_load_raider(i, id);
            read.push("RaidId");
        }
        read
    }

    /// `VariantUtils.readVariant`. Game data without the registry takes the ids in `vanilla`.
    fn read_variant(&self, input: &Input, registry: &str, vanilla: &[&'static str]) -> Option<&'static str> {
        let name = full(input.text("variant")?);
        match self.p.data.spawn_variants.get(registry) {
            Some(all) => all.iter().find(|(id, _)| *id == name).map(|(id, _)| crate::enchant::intern(id)),
            None => vanilla.iter().find(|id| **id == name).copied(),
        }
    }

    /// `ItemBasedSteering`: whether it is boosting, for how long so far, and how long the boost is.
    fn boost_state(&self, i: usize) -> Option<(bool, i32, i32)> {
        let pig = self.mob_ext::<PigExt>(i).map(|e| (e.boosting, e.boost_time, e.boost_time_total));
        pig.or_else(|| self.mob_ext::<StriderExt>(i).map(|e| (e.boosting, e.boost_time, e.boost_time_total)))
    }

    /// `ItemBasedSteering.load`: without a boost there is no length to it.
    fn read_steering(&mut self, i: usize, input: &Input) {
        let empty = Map::new();
        let steering = Input(match input.0.get("item_based_steering") {
            Some(Nbt::Compound(m)) => m,
            _ => &empty,
        });
        let boosting = steering.flag("boosting");
        let time = steering.int_or("boost_time", 0);
        let total = if boosting { steering.int_or("boost_time_total", 0) } else { 0 };
        if let Some(e) = self.mob_ext_mut::<PigExt>(i) {
            (e.boosting, e.boost_time, e.boost_time_total) = (boosting, time, total);
        } else if let Some(e) = self.mob_ext_mut::<StriderExt>(i) {
            (e.boosting, e.boost_time, e.boost_time_total) = (boosting, time, total);
        }
    }

    /// The part of `readAdditionalSaveData` that sets how a mob looks, with what comes with it.
    fn read_looks(&mut self, i: usize, input: &Input, read: &mut Vec<&'static str>) {
        const CLIMATES: &[&str] = &["minecraft:temperate", "minecraft:warm", "minecraft:cold"];
        let voice = |all: &[&'static str]| {
            let name = full(input.text("sound_variant")?);
            all.iter().find(|id| **id == name).copied()
        };
        match self.living(i).id.clone().trim_start_matches("minecraft:") {
            "cow" => {
                let v = self.read_variant(input, "minecraft:cow_variant", CLIMATES);
                if let Some(e) = self.mob_ext_mut::<CowExt>(i) {
                    e.variant = v.unwrap_or(e.variant);
                    e.sound_variant = voice(&COW_SOUND_VARIANTS).unwrap_or(e.sound_variant);
                }
                read.extend(["variant", "sound_variant"]);
            }
            "chicken" => {
                let v = self.read_variant(input, "minecraft:chicken_variant", CLIMATES);
                if let Some(e) = self.mob_ext_mut::<ChickenExt>(i) {
                    e.variant = v.unwrap_or(e.variant);
                    e.sound_variant = voice(&CHICKEN_SOUND_VARIANTS).unwrap_or(e.sound_variant);
                }
                read.extend(["variant", "sound_variant"]);
            }
            "pig" => {
                let v = self.read_variant(input, "minecraft:pig_variant", CLIMATES);
                if let Some(e) = self.mob_ext_mut::<PigExt>(i) {
                    e.variant = v.unwrap_or(e.variant);
                    e.sound_variant = voice(&PIG_SOUND_VARIANTS).unwrap_or(e.sound_variant);
                }
                read.extend(["variant", "sound_variant"]);
                self.read_steering(i, input);
                read.push("item_based_steering");
            }
            "strider" => {
                self.read_steering(i, input);
                read.push("item_based_steering");
            }
            "frog" => {
                let v = self.read_variant(input, "minecraft:frog_variant", CLIMATES);
                if let Some(e) = self.mob_ext_mut::<FrogExt>(i) {
                    e.variant = v.unwrap_or(e.variant);
                }
                read.push("variant");
            }
            "zombie_nautilus" => {
                let v = self.read_variant(input, "minecraft:zombie_nautilus_variant", &CLIMATES[..2]);
                if let Some(e) = self.mob_ext_mut::<NautilusExt>(i) {
                    e.warm = v.map_or(e.warm, |v| v == "minecraft:warm");
                }
                read.push("variant");
            }
            "cat" => {
                let v = self.read_variant(input, "minecraft:cat_variant", &CAT_VARIANTS);
                if let Some(e) = self.mob_ext_mut::<FelineExt>(i) {
                    e.variant = v.unwrap_or(e.variant);
                    e.sound_variant = voice(&CAT_SOUND_VARIANTS).unwrap_or(e.sound_variant);
                    e.collar = input.dye("CollarColor", "red").into();
                }
                read.extend(["variant", "sound_variant", "CollarColor"]);
            }
            "wolf" => {
                let v = self.read_variant(input, "minecraft:wolf_variant", WOLF_VARIANTS);
                if let Some(e) = self.mob_ext_mut::<WolfExt>(i) {
                    e.variant = v.unwrap_or(e.variant);
                    e.sound_variant = voice(&WOLF_SOUND_VARIANTS).unwrap_or(e.sound_variant);
                    e.collar = input.dye("CollarColor", "red").into();
                }
                read.extend(["variant", "sound_variant", "CollarColor"]);
            }
            "ocelot" => {
                self.ocelot_set_trusting(i, input.flag("Trusting"));
                read.push("Trusting");
            }
            "axolotl" => {
                let v = usize::try_from(input.int_or("Variant", 0)).ok().filter(|k| *k < AXOLOTL_VARIANTS.len());
                if let Some(e) = self.mob_ext_mut::<AxolotlExt>(i) {
                    e.variant = v.unwrap_or(0);
                }
                read.push("Variant");
            }
            "parrot" => {
                if let Some(e) = self.mob_ext_mut::<ParrotExt>(i) {
                    e.variant = input.int_or("Variant", 0).clamp(0, PARROT_VARIANTS.len() as i32 - 1) as usize;
                }
                read.push("Variant");
            }
            "mooshroom" => {
                let stew = input.0.get("stew_effects").and_then(stew_effects);
                if let Some(e) = self.mob_ext_mut::<MooshroomExt>(i) {
                    e.brown = input.text("Type") == Some("brown");
                    e.stew_effects = stew;
                }
                read.extend(["Type", "stew_effects"]);
            }
            "rabbit" => {
                // `ByIdMap.sparse`: any other id is a brown rabbit.
                let v = match input.int_or("RabbitType", 0) {
                    1 => RabbitVariant::White,
                    2 => RabbitVariant::Black,
                    3 => RabbitVariant::WhiteSplotched,
                    4 => RabbitVariant::Gold,
                    5 => RabbitVariant::Salt,
                    99 => RabbitVariant::Evil,
                    _ => RabbitVariant::Brown,
                };
                self.load_rabbit_variant(i, v);
                read.push("RabbitType");
            }
            "fox" => {
                let trusted = match input.0.get("Trusted") {
                    Some(Nbt::List(l)) => l.iter().filter_map(|v| self.entity_by_uuid(v)).collect(),
                    _ => Vec::new(),
                };
                let variant = if input.text("Type") == Some("snow") { "snow" } else { "red" };
                self.load_fox(i, trusted, variant, ["Sleeping", "Sitting", "Crouching"].map(|k| input.flag(k)));
                read.extend(["Trusted", "Type", "Sleeping", "Sitting", "Crouching"]);
            }
            "armadillo" => {
                let name = input.text("state");
                let state = ARMADILLO_STATES.iter().find(|(_, s)| Some(*s) == name);
                armadillo_switch_to_state(self, i, state.map_or(ArmadilloState::Idle, |s| s.0));
                read.push("state");
            }
            "salmon" | "pufferfish" | "tropical_fish" => {
                let size = match input.text("type") {
                    Some("small") => SalmonVariant::Small,
                    Some("large") => SalmonVariant::Large,
                    _ => SalmonVariant::Medium,
                };
                self.load_fish(i, size, input.int_or("PuffState", 0), input.int_or("Variant", 0));
                read.push(match self.living(i).id.as_str() {
                    "minecraft:salmon" => "type",
                    "minecraft:pufferfish" => "PuffState",
                    _ => "Variant",
                });
            }
            "tadpole" => {
                read.push("Age");
                tadpole_set_age(self, i, input.int_or("Age", 0));
            }
            "wandering_trader" => {
                let age = self.mob(i).age.max(0);
                self.mob_set_age(i, age);
            }
            "skeleton_horse" => {
                self.load_horse_trap(i, input.flag("SkeletonTrap"));
                read.push("SkeletonTrap");
            }
            _ => {}
        }
        if self.entity_is_class(i, "AbstractChestedHorse") {
            if self.entity_is_class(i, "Llama")
                && let Some(e) = self.mob_ext_mut::<HorseExt>(i)
            {
                e.strength = input.int_or("Strength", 0).clamp(1, 5);
                e.variant = input.int_or("Variant", 0).clamp(0, LLAMA_VARIANTS.len() as i32 - 1);
                read.extend(["Strength", "Variant"]);
            }
            let items = match input.0.get("Items") {
                Some(Nbt::List(l)) => l.iter().filter_map(|v| self.slotted(v)).collect(),
                _ => Vec::new(),
            };
            self.load_horse_chest(i, input.flag("ChestedHorse"), items);
            read.extend(["ChestedHorse", "Items"]);
        }
    }

    /// `ConversionTracker.readAdditionalSaveData` of zombies and skeletons, with what they read
    /// around it.
    fn read_conversion(&mut self, i: usize, input: &Input, read: &mut Vec<&'static str>) {
        if self.entity_is_class(i, "AbstractSkeleton") {
            if self.entity_is_class(i, "Skeleton")
                && let Some(e) = self.mob_ext_mut::<SkeletonExt>(i)
            {
                e.freezing.read(input, "FreezingTime", "StrayConversionTime");
                read.extend(["FreezingTime", "StrayConversionTime"]);
            }
            self.skeleton_reassess_weapon_goal(i);
        }
        if self.entity_is_class(i, "Zombie") && self.mob_ext::<ZombieExt>(i).is_some() {
            self.zombie_set_can_break_doors(i, input.flag("CanBreakDoors"));
            read.push("CanBreakDoors");
            let v = zombie_variant_of(self, i);
            if let (Some(v), Some(e)) = (v, self.mob_ext_mut::<ZombieExt>(i)) {
                if v.drowns_into().is_some() {
                    e.drowning.read(input, "InWaterTime", "DrownedConversionTime");
                    read.extend(["InWaterTime", "DrownedConversionTime"]);
                }
                if v.freezes_into().is_some() {
                    e.freezing.read(input, "FreezingTime", "FrostbiteConversionTime");
                    read.extend(["FreezingTime", "FrostbiteConversionTime"]);
                }
            }
        }
    }

    /// `readAdditionalSaveData` of `AbstractVillager`, `Villager` and `ZombieVillager`, and the
    /// inventories of `InventoryCarrier`.
    fn read_trader(&mut self, i: usize, input: &Input, read: &mut Vec<&'static str>) {
        let size = match self.living(i).id.as_str() {
            "minecraft:villager" | "minecraft:wandering_trader" | "minecraft:piglin" => 8,
            "minecraft:pillager" => 5,
            "minecraft:allay" => 1,
            "minecraft:zombie_villager" => 0,
            _ => return,
        };
        let offers = input.0.get("Offers").and_then(|v| self.offers_from_nbt(v));
        let gossips = input.0.get("Gossips").and_then(|v| self.gossips_from_nbt(v));
        if size > 0 {
            read.push("Inventory");
            if let Some(inventory) = self.inventory_from_nbt(input, size) {
                if let Some(e) = self.mob_ext_mut::<VillagerExt>(i) {
                    e.inventory = inventory;
                } else if let Some(e) = self.mob_ext_mut::<TraderExt>(i) {
                    e.inventory = inventory;
                } else if let Some(e) = self.mob_ext_mut::<PiglinExt>(i) {
                    e.inventory = inventory;
                } else if let Some(e) = self.mob_ext_mut::<RaiderExt>(i) {
                    e.inventory = inventory;
                } else if let Some(e) = self.mob_ext_mut::<AllayExt>(i) {
                    e.inventory = inventory;
                }
            }
        }
        if let Some(e) = self.mob_ext_mut::<TraderExt>(i) {
            e.offers = offers;
            read.push("Offers");
        } else if self.mob_ext::<VillagerExt>(i).is_some() {
            let data = self.villager_data_from_nbt(input, |_| VillagerData::default());
            if let Some(e) = self.mob_ext_mut::<VillagerExt>(i) {
                e.finalized |= data.is_some();
                e.data = data.unwrap_or(e.data);
                e.offers = offers;
                e.gossips = gossips.unwrap_or_default();
            }
            read.extend(["Offers", "Gossips", "VillagerData", "VillagerDataFinalized"]);
        } else if self.living(i).id == "minecraft:zombie_villager" {
            // `VILLAGER_PROFESSION.getRandom(this.random)`, only when the data is missing.
            let data = self.villager_data_from_nbt(input, |sim| VillagerData {
                profession: Profession::ALL[sim.entities[i].random.next_int(15) as usize],
                ..Default::default()
            });
            if let Some(e) = self.mob_ext_mut::<ZombieExt>(i) {
                e.villager_data_finalized |= data.is_some();
                e.villager_data = data.unwrap_or(e.villager_data);
                e.trade_offers = offers;
                e.gossips = gossips;
                e.villager_converting = false;
                e.villager_conversion_time = -1;
            }
            let time = input.int_or("ConversionTime", -1);
            if time != -1 {
                let player = input.0.get("ConversionPlayer").and_then(|v| self.entity_by_uuid(v));
                self.zombie_villager_start_converting(i, player, time);
            }
            read.extend([
                "Offers",
                "Gossips",
                "VillagerData",
                "VillagerDataFinalized",
                "ConversionTime",
                "ConversionPlayer",
            ]);
        }
    }

    /// `ItemStackWithSlot.CODEC`: the slot is an unsigned byte, 0 when missing.
    fn slotted(&self, v: &Nbt) -> Option<(usize, crate::world::Stack)> {
        let Nbt::Compound(m) = v else { return None };
        Some((Input(m).int_or("Slot", 0) as u8 as usize, self.stack_from_nbt(v)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mob::brain::Memory;
    use rdk_core::nbt::{from_snbt, path};

    fn sim() -> Sim {
        let data = rdk_core::standard::data();
        let rules = crate::Rules::detect(&data);
        Sim::new(data, rules)
    }

    /// A misspelt class would silently save nothing.
    #[test]
    fn every_class_is_one_of_the_games() {
        let sim = sim();
        for class in PLAIN.iter().chain(NOT_WRITTEN.iter().map(|(c, _)| c)).filter(|c| **c != "Player") {
            assert!(sim.p.data.entities.iter().any(|(_, cs)| cs.iter().any(|c| c == class)), "{class}");
        }
    }

    /// The key, the default and another value of each `getXOr` and `putX`, copied from the classes
    /// of the game. The default is empty where it is drawn or left out.
    #[test]
    fn keys_types_and_defaults_are_the_games() {
        let table: &[(&str, &[(&str, &str, &str)])] = &[
            (
                "Mob",
                &[
                    ("HurtTime", "0s", "7s"),
                    ("AbsorptionAmount", "0f", ""),
                    ("FallFlying", "0b", ""),
                    ("current_impulse_context_reset_grace_time", "0", "9"),
                    ("PersistenceRequired", "0b", "1b"),
                    ("LeftHanded", "0b", "1b"),
                    ("NoAI", "", "1b"),
                ],
            ),
            // The types of `CHILDLESS` are left out.
            ("AgeableMob", &[("Age", "0", "77"), ("ForcedAge", "0", "5"), ("AgeLocked", "0b", "1b")]),
            ("Tadpole", &[("Age", "0", "77"), ("AgeLocked", "0b", "1b")]),
            ("Animal", &[("InLove", "0", "50")]),
            ("TamableAnimal", &[("Sitting", "0b", "1b")]),
            ("Bat", &[("BatFlags", "0b", "1b")]),
            (
                "EnderDragon",
                &[("DragonPhase", "", "6"), ("DragonDeathTime", "0", "18"), ("sitting_damage_received", "0f", "1.5f")],
            ),
            ("WitherBoss", &[("Invul", "0", "19")]),
            ("Raider", &[("Wave", "0", "2"), ("CanJoinRaid", "0b", "1b")]),
            ("PatrollingMonster", &[("PatrolLeader", "0b", "1b"), ("Patrolling", "0b", "1b")]),
            ("Turtle", &[("has_egg", "0b", "1b")]),
            (
                "Bee",
                &[
                    ("HasNectar", "0b", "1b"),
                    ("HasStung", "0b", "1b"),
                    ("TicksSincePollination", "0", "5"),
                    ("CannotEnterHiveTicks", "0", "6"),
                    ("CropsGrownSincePollination", "0", "7"),
                ],
            ),
            ("Fox", &[("Sleeping", "0b", "1b"), ("Sitting", "0b", "1b"), ("Crouching", "0b", "1b")]),
            ("Dolphin", &[("GotFish", "0b", "1b"), ("Moistness", "2400", "11")]),
            ("GlowSquid", &[("DarkTicksRemaining", "0", "17")]),
            ("Allay", &[("DuplicationCooldown", "0L", "29L")]),
            ("Camel", &[("LastPoseTick", "0L", "-30L")]),
            ("Sheep", &[("Sheared", "0b", "1b")]),
            ("Horse", &[("Variant", "0", "3")]),
            ("TraderLlama", &[("DespawnDelay", "47999", "14")]),
            ("SkeletonHorse", &[("SkeletonTrap", "0b", "1b"), ("SkeletonTrapTime", "0", "13")]),
            // `setStrength` keeps it from 1 to 5.
            ("Llama", &[("Strength", "1", "4")]),
            (
                "AbstractHorse",
                &[("EatingHaystack", "0b", "1b"), ("Bred", "0b", "1b"), ("Temper", "0", "12"), ("Tame", "0b", "1b")],
            ),
            ("AbstractChestedHorse", &[("ChestedHorse", "0b", "1b")]),
            ("Goat", &[("IsScreamingGoat", "0b", "1b"), ("HasLeftHorn", "1b", "0b"), ("HasRightHorn", "1b", "0b")]),
            ("Chicken", &[("IsChickenJockey", "0b", "1b"), ("EggLayTime", "", "77")]),
            ("Ocelot", &[("Trusting", "0b", "1b")]),
            ("Rabbit", &[("MoreCarrotTicks", "0", "16")]),
            ("CopperGolem", &[("next_weather_age", "-1L", "15L")]),
            ("IronGolem", &[("PlayerCreated", "0b", "1b")]),
            ("SnowGolem", &[("Pumpkin", "1b", "0b")]),
            ("AbstractFish", &[("FromBucket", "0b", "1b")]),
            ("Pufferfish", &[("PuffState", "0", "2")]),
            ("Armadillo", &[("scute_time", "", "28")]),
            ("Axolotl", &[("FromBucket", "0b", "1b")]),
            ("WanderingTrader", &[("DespawnDelay", "0", "14")]),
            ("Zoglin", &[("IsBaby", "0b", "1b")]),
            ("Vex", &[("life_ticks", "", "21")]),
            (
                "Villager",
                &[
                    ("FoodLevel", "0b", "9b"),
                    ("Xp", "0", "25"),
                    ("LastRestock", "0L", "26L"),
                    ("LastGossipDecay", "0L", "27L"),
                    ("RestocksToday", "0", "1"),
                    ("VillagerDataFinalized", "0b", "1b"),
                ],
            ),
            ("Ghast", &[("ExplosionPower", "1b", "4b")]),
            ("Endermite", &[("Lifetime", "0", "20")]),
            ("Phantom", &[("size", "0", "4")]),
            ("Ravager", &[("AttackTick", "0", "3"), ("StunTick", "0", "4"), ("RoarTick", "0", "5")]),
            ("Shulker", &[("Peek", "0b", "30b"), ("Color", "16b", "5b")]),
            (
                "Creeper",
                &[
                    ("powered", "0b", "1b"),
                    ("Fuse", "30s", "40s"),
                    ("ExplosionRadius", "3b", "5b"),
                    ("ignited", "0b", "1b"),
                ],
            ),
            ("AbstractCubeMob", &[("Size", "0", "2"), ("wasOnGround", "0b", "1b")]),
            ("SulfurCube", &[("pickup_timer", "0", "22"), ("from_bucket", "0b", "1b"), ("fuse", "-1", "23")]),
            ("Zombie", &[("IsBaby", "0b", "1b"), ("CanBreakDoors", "0b", "1b"), ("CanPickUpLoot", "0b", "1b")]),
            (
                "ZombieVillager",
                &[("ConversionTime", "-1", "300"), ("Xp", "0", "25"), ("VillagerDataFinalized", "0b", "1b")],
            ),
            ("Bogged", &[("sheared", "0b", "1b")]),
            ("SpellcasterIllager", &[("SpellTicks", "0", "6")]),
            ("Vindicator", &[("Johnny", "", "1b")]),
            ("Piglin", &[("IsBaby", "0b", "1b"), ("CannotHunt", "0b", "1b")]),
            (
                "AbstractPiglin",
                &[
                    ("IsImmuneToZombification", "0b", "1b"),
                    ("TimeInOverworld", "0", "24"),
                    ("CanPickUpLoot", "1b", "0b"),
                ],
            ),
            (
                "Hoglin",
                &[
                    ("IsImmuneToZombification", "0b", "1b"),
                    ("TimeInOverworld", "0", "24"),
                    ("CannotBeHunted", "0b", "1b"),
                ],
            ),
        ];
        // `AgeableMob` saves no age where `canBeABaby` is false.
        const CHILDLESS: [&str; 6] = ["CamelHusk", "Frog", "MagmaCube", "Parrot", "Slime", "ZombieNautilus"];
        let mut sim = sim();
        let mobs: Vec<(String, Vec<String>)> =
            sim.p.data.entities.iter().filter(|(_, c)| c.iter().any(|c| c == "Mob")).cloned().collect();
        let mut wrong = Vec::new();
        for (class, keys) in table {
            let is = |c: &[String], class: &str| c.iter().any(|c| c == class);
            let left_out = |c: &[String]| *class == "AgeableMob" && CHILDLESS.iter().any(|x| is(c, x));
            let ids: Vec<&String> =
                mobs.iter().filter(|(_, c)| is(c, class) && !left_out(c)).map(|(id, _)| id).collect();
            assert!(!ids.is_empty(), "{class}");
            for id in ids {
                let mut check = |tag: Map, key: &str, want: &str| {
                    let Some(uid) = sim.load_entity(&Nbt::Compound(tag), Some([0.5, 5.0, 0.5])) else { return };
                    let i = sim.index_of(uid).unwrap();
                    let Nbt::Compound(m) = sim.saved_entity(i) else { panic!("{id}") };
                    if m.get(key) != Some(&from_snbt(want).unwrap()) {
                        wrong.push(format!("{id} {key}: {:?}, not {want}", m.get(key)));
                    }
                    sim.discard_new(&[uid]);
                };
                let plain = Map::from([("id".to_string(), Nbt::String(id.clone()))]);
                for (key, default, other) in *keys {
                    if !default.is_empty() {
                        check(plain.clone(), key, default);
                    }
                    if !other.is_empty() {
                        let mut tag = plain.clone();
                        tag.insert(key.to_string(), from_snbt(other).unwrap());
                        check(tag, key, other);
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// `Rabbit.setVariant(EVIL)` names a killer bunny that has no name.
    #[test]
    fn a_killer_bunny_has_its_name() {
        let mut sim = sim();
        let mut name = |tag: &str| {
            let i = load(&mut sim, tag);
            (saved(&sim, i, "CustomName"), sim.mob(i).named)
        };
        let given = from_snbt(r#"{translate:"entity.minecraft.killer_bunny"}"#).ok();
        assert_eq!(name("{id:rabbit,RabbitType:99}"), (given, true));
        assert_eq!(name(r#"{id:rabbit,RabbitType:99,CustomName:"Bun"}"#), (Some(Nbt::String("Bun".into())), true));
        assert_eq!(name("{id:rabbit,RabbitType:1}"), (None, false));
    }

    #[test]
    fn a_stew_effect_that_is_none_is_left_out() {
        let mut sim = sim();
        let i = load(&mut sim, r#"{id:mooshroom,stew_effects:[{id:"no_such"},{id:"minecraft:poison",duration:7}]}"#);
        assert_eq!(saved(&sim, i, "stew_effects"), from_snbt(r#"[{id:"minecraft:poison",duration:7}]"#).ok());
    }

    /// `LivingEntity.readAdditionalSaveData` leaves a new sleeper where it was saved. One already
    /// in the level goes onto its bed, 0.5625 + 0.125 up, or gets up when there is none.
    #[test]
    fn a_sleeper_goes_to_its_bed_once_it_has_ticked() {
        let mut sim = sim();
        let bed = Pos::new(0, 2, 0);
        let s = sim
            .p
            .data
            .id_of(&rdk_core::BlockState::parse("red_bed[part=head,facing=north,occupied=true]").unwrap())
            .unwrap();
        sim.put(bed, s);
        let i = load(&mut sim, "{id:villager,Pos:[0.5d,2.7d,0.5d],sleeping_pos:[I;0,2,0]}");
        let at = sim.entities[i].pos;
        assert!(sim.is_sleeping(i));
        assert_ne!(at[1], 2.6875);
        assert!(!sim.notes().iter().any(|n| n.what.contains("asleep")));
        let Nbt::Compound(tag) = sim.saved_entity(i) else { panic!() };
        sim.entities[i].first_tick = false;
        sim.read_entity(i, &tag);
        assert_eq!((sim.is_sleeping(i), sim.entities[i].pos), (true, [0.5, 2.6875, 0.5]));
        let air = sim.air();
        sim.put(bed, air);
        sim.read_entity(i, &tag);
        assert!(!sim.is_sleeping(i));
    }

    #[test]
    fn every_mob_saves_what_it_loads() {
        let mut sim = sim();
        let fields = r#"{Variant:3,variant:"minecraft:cold",FromBucket:1b,from_bucket:1b,hive_pos:[I;1,2,3],flower_pos:[I;4,5,6],
            HasNectar:1b,HasStung:1b,TicksSincePollination:5,CannotEnterHiveTicks:6,CropsGrownSincePollination:7,
            anger_end_time:900L,IsChickenJockey:1b,EggLayTime:77,GotFish:1b,Moistness:11,EatingHaystack:1b,Bred:1b,
            Temper:12,Tame:1b,SkeletonTrapTime:13,DespawnDelay:14,IsScreamingGoat:1b,HasLeftHorn:0b,HasRightHorn:0b,
            next_weather_age:15L,weather_state:"weathered",PlayerCreated:1b,Pumpkin:0b,MoreCarrotTicks:16,
            DarkTicksRemaining:17,has_egg:1b,DragonPhase:6,DragonDeathTime:18,sitting_damage_received:1.5f,Invul:19,Lifetime:20,
            patrol_target:[I;7,8,9],PatrolLeader:1b,Patrolling:1b,Wave:2,CanJoinRaid:1b,AttackTick:3,StunTick:4,
            RoarTick:5,SpellTicks:6,anchor_pos:[I;1,1,1],size:4,Peek:30b,AttachFace:3b,Color:5b,bound_pos:[I;2,2,2],
            life_ticks:21,wasOnGround:1b,pickup_timer:22,fuse:23,IsImmuneToZombification:1b,TimeInOverworld:24,
            CannotBeHunted:1b,CannotHunt:1b,sheared:1b,FoodLevel:9b,Xp:25,LastRestock:26L,LastGossipDecay:27L,
            RestocksToday:1,wander_target:[I;3,3,3],MainGene:"lazy",HiddenGene:"weak",BatFlags:1b,scute_time:28,
            DuplicationCooldown:29L,carriedBlockState:"minecraft:dirt",LeftHanded:1b,home_pos:[I;6,5,4],
            sound_variant:"minecraft:classic",CollarColor:11b,Trusting:1b,type:"large",PuffState:2,AgeLocked:1b,
            still_timeout:7,RabbitType:99,SkeletonTrap:1b,Strength:4,ChestedHorse:1b,
            Items:[{Slot:1b,id:"minecraft:stick",count:3},{Slot:14b,id:"minecraft:bone",count:1}],
            stew_effects:[{id:"minecraft:saturation",duration:7},{id:"minecraft:poison"}],
            Trusted:[[I;1,2,3,4],[I;5,6,7,8]],Sleeping:1b,Sitting:1b,Crouching:1b,state:"scared",Age:23,
            Inventory:[{id:"minecraft:bread",count:5}],CanBreakDoors:1b,StrayConversionTime:200,FrostbiteConversionTime:210,ConversionTime:300,
            ConversionPlayer:[I;1,2,3,5],VillagerDataFinalized:1b,DrownedConversionTime:40,
            anger:{suspects:[{uuid:[I;1,2,3,4],anger:140},{uuid:[I;5,6,7,8],anger:30}]},
            listener:{selector:{tick:8L,event:{game_event:"minecraft:step",distance:2.5f,pos:[1.0d,2.0d,3.0d],source:[I;1,2,3,4]}},
                event_delay:3,event:{game_event:"minecraft:eat",distance:4.0f,pos:[3.0d,2.0d,1.0d],source:[I;1,2,3,4],projectile_owner:[I;5,6,7,8]}},
            Gossips:[{Target:[I;1,2,3,4],Type:"trading",Value:90}],
            Offers:{Recipes:[
                {buy:{id:"minecraft:emerald",count:3},sell:{id:"minecraft:bread",count:2}},
                {buy:{id:"minecraft:paper",count:9,components:{"minecraft:damage":1}},
                 buyB:{id:"minecraft:book",count:1},sell:{id:"minecraft:emerald",count:1},uses:2,maxUses:12,
                 rewardExp:0b,specialPrice:-1,demand:5,priceMultiplier:0.05f,xp:10}]}}"#;
        let Ok(Nbt::Compound(fields)) = from_snbt(fields) else { panic!("bad data") };
        // Values for keys that differ between types.
        let own = |id: &str, k: &str| {
            Some(match (id, k) {
                ("mooshroom", "Type") => Nbt::String("brown".into()),
                ("fox", "Type") => Nbt::String("snow".into()),
                ("tropical_fish", "Variant") => Nbt::Int(1 | 2 << 8 | 3 << 16 | 4 << 24),
                ("zombie_nautilus", "variant") => Nbt::String("minecraft:warm".into()),
                ("cat", "variant") => Nbt::String("minecraft:siamese".into()),
                ("wolf", "variant") => Nbt::String("minecraft:snowy".into()),
                ("llama" | "trader_llama", "Items") => {
                    from_snbt(r#"[{Slot:1b,id:"minecraft:stick",count:3}]"#).unwrap()
                }
                _ => return None,
            })
        };
        // Every memory with a codec. A brain keeps only those it registers.
        let memories = r#"{"minecraft:home":{value:{dimension:"minecraft:overworld",pos:[I;4,5,6]}},
            "minecraft:visited_block_positions":{value:[{dimension:"minecraft:overworld",pos:[I;4,5,6]}],ttl:9L},
            "minecraft:unreachable_transport_block_positions":{value:[{dimension:"minecraft:overworld",pos:[I;4,5,6]}]},
            "minecraft:job_site":{value:{dimension:"minecraft:overworld",pos:[I;4,5,6]},ttl:9L},
            "minecraft:potential_job_site":{value:{dimension:"minecraft:overworld",pos:[I;4,5,6]}},
            "minecraft:meeting_point":{value:{dimension:"minecraft:overworld",pos:[I;4,5,6]},ttl:9L},
            "minecraft:golem_detected_recently":{value:1b},
            "minecraft:danger_detected_recently":{value:1b,ttl:9L},
            "minecraft:last_slept":{value:8L},
            "minecraft:last_woken":{value:8L,ttl:9L},
            "minecraft:last_worked_at_poi":{value:8L},
            "minecraft:play_dead_ticks":{value:7,ttl:9L},
            "minecraft:temptation_cooldown_ticks":{value:7},
            "minecraft:gaze_cooldown_ticks":{value:7,ttl:9L},
            "minecraft:long_jump_cooling_down":{value:7},
            "minecraft:has_hunting_cooldown":{value:1b,ttl:9L},
            "minecraft:ram_cooldown_ticks":{value:7},
            "minecraft:is_in_water":{value:{},ttl:9L},
            "minecraft:is_pregnant":{value:{}},
            "minecraft:is_panicking":{value:1b,ttl:9L},
            "minecraft:charge_cooldown_ticks":{value:7},
            "minecraft:attack_target_cooldown":{value:7,ttl:9L},
            "minecraft:angry_at":{value:[I;1,2,3,4]},
            "minecraft:universal_anger":{value:1b,ttl:9L},
            "minecraft:admiring_item":{value:1b},
            "minecraft:admiring_disabled":{value:1b,ttl:9L},
            "minecraft:hunted_recently":{value:1b},
            "minecraft:recent_projectile":{value:{},ttl:9L},
            "minecraft:is_sniffing":{value:{}},
            "minecraft:is_emerging":{value:{},ttl:9L},
            "minecraft:roar_sound_delay":{value:{}},
            "minecraft:dig_cooldown":{value:{},ttl:9L},
            "minecraft:roar_sound_cooldown":{value:{}},
            "minecraft:sniff_cooldown":{value:{},ttl:9L},
            "minecraft:touch_cooldown":{value:{}},
            "minecraft:vibration_cooldown":{value:{},ttl:9L},
            "minecraft:sonic_boom_cooldown":{value:{}},
            "minecraft:sonic_boom_sound_cooldown":{value:{},ttl:9L},
            "minecraft:sonic_boom_sound_delay":{value:{}},
            "minecraft:liked_player":{value:[I;1,2,3,4],ttl:9L},
            "minecraft:liked_noteblock":{value:{dimension:"minecraft:overworld",pos:[I;4,5,6]}},
            "minecraft:liked_noteblock_cooldown_ticks":{value:7,ttl:9L},
            "minecraft:item_pickup_cooldown_ticks":{value:7},
            "minecraft:sniffer_explored_positions":{value:[{dimension:"minecraft:overworld",pos:[I;4,5,6]}],ttl:9L},
            "minecraft:breeze_jump_cooldown":{value:{}},
            "minecraft:breeze_shoot":{value:{},ttl:9L},
            "minecraft:breeze_shoot_charging":{value:{}},
            "minecraft:breeze_shoot_recover":{value:{},ttl:9L},
            "minecraft:breeze_shoot_cooldown":{value:{}},
            "minecraft:breeze_jump_inhaling":{value:{},ttl:9L},
            "minecraft:breeze_jump_target":{value:[I;1,2,3]},
            "minecraft:breeze_leaving_water":{value:{},ttl:9L}}"#;
        let Ok(Nbt::Compound(memories)) = from_snbt(memories) else { panic!("bad data") };
        let mut remembered = std::collections::HashSet::new();
        let types: Vec<String> = sim
            .p
            .data
            .entities
            .iter()
            .filter(|(_, c)| c.iter().any(|c| c == "Mob"))
            .map(|(id, _)| id.clone())
            .collect();
        let mut loaded = 0;
        let mut seen = std::collections::HashSet::new();
        for (n, id) in types.iter().enumerate() {
            let mut tag = fields.clone();
            tag.insert("id".into(), Nbt::String(id.clone()));
            tag.insert("DeathLootTable".into(), Nbt::String("minecraft:entities/cow".into()));
            tag.insert("DeathLootTableSeed".into(), Nbt::Long(9));
            tag.insert(
                "Brain".into(),
                Nbt::Compound([("memories".to_string(), Nbt::Compound(memories.clone()))].into()),
            );
            let short = id.trim_start_matches("minecraft:");
            for k in fields.keys().map(String::as_str).chain(["Type"]) {
                tag.extend(own(short, k).map(|v| (k.to_string(), v)));
            }
            let Some(uid) = sim.load_entity(&Nbt::Compound(tag.clone()), Some([n as f64 * 8.0, 5.0, 0.0])) else {
                continue;
            };
            loaded += 1;
            let i = sim.index_of(uid).unwrap();
            assert_eq!(path(&sim.saved_entity(i), &["LeftHanded"]), Some(&Nbt::Byte(1)), "{id}");
            for (k, v) in sim.saved_mob_type(i) {
                if let Some(want) = tag.get(k) {
                    assert_eq!(&v, want, "{k} of {id}");
                    seen.insert(k);
                }
            }
            if let Some(Nbt::Compound(kept)) = path(&sim.saved_entity(i), &["Brain", "memories"]) {
                for (k, v) in kept {
                    assert_eq!(Some(v), memories.get(k), "{k} of {id}");
                    remembered.insert(k.clone());
                }
            }
            // The whole of it, written, read and written again.
            let Nbt::Compound(mut first) = sim.saved_entity(i) else { panic!("{id}") };
            first.insert("id".into(), Nbt::String(id.clone()));
            let mut again = sim.clone();
            let uid = again.load_entity(&Nbt::Compound(first.clone()), None).unwrap();
            let Nbt::Compound(second) = again.saved_entity(again.index_of(uid).unwrap()) else { panic!("{id}") };
            for k in first.keys().chain(second.keys()).filter(|k| *k != "id") {
                assert_eq!(first.get(k), second.get(k), "{k} of {id}");
            }
        }
        assert!(loaded > 70, "only {loaded} types");
        let missed: Vec<&String> =
            fields.keys().filter(|k| !seen.contains(k.as_str()) && k.as_str() != "LeftHanded").collect();
        assert!(missed.is_empty(), "no type saves {missed:?}");
        let forgotten: Vec<&String> = memories.keys().filter(|k| !remembered.contains(*k)).collect();
        // `WorkAtPoi` sets it, but no brain registers it, so `setMemoryInternal` drops it.
        assert_eq!(forgotten, ["minecraft:last_worked_at_poi"]);
    }

    fn load(sim: &mut Sim, tag: &str) -> usize {
        let uid = sim.load_entity(&from_snbt(tag).unwrap(), Some([0.5, 5.0, 0.5])).unwrap();
        sim.index_of(uid).unwrap()
    }

    fn saved(sim: &Sim, i: usize, key: &str) -> Option<Nbt> {
        path(&sim.saved_entity(i), &[key]).cloned()
    }

    /// `ByIdMap` for ids out of range, and the defaults without the key.
    #[test]
    fn ids_out_of_range_are_mapped_as_the_game_does() {
        for (tag, key, want) in [
            // `DyeColor` and `Axolotl.Variant` use `ZERO`, not the nearest. The id is cut to a byte
            // first.
            ("{id:sheep,Color:16b}", "Color", "0b"),
            // `EnderDragonPhase.getById` gives the first. Without the key, the dragon hovers.
            ("{id:ender_dragon,DragonPhase:9}", "DragonPhase", "9"),
            ("{id:ender_dragon,DragonPhase:11}", "DragonPhase", "0"),
            ("{id:ender_dragon}", "DragonPhase", "10"),
            ("{id:sheep,Color:-1b}", "Color", "0b"),
            ("{id:sheep,Color:270}", "Color", "14b"),
            ("{id:wolf,CollarColor:99b}", "CollarColor", "0b"),
            ("{id:wolf}", "CollarColor", "14b"),
            ("{id:axolotl,Variant:5}", "Variant", "0"),
            // `Parrot.Variant` and `Llama.Variant` use `CLAMP`.
            ("{id:parrot,Variant:9}", "Variant", "4"),
            ("{id:llama,Variant:-2}", "Variant", "0"),
            ("{id:llama,Variant:9}", "Variant", "3"),
            ("{id:llama,Strength:9}", "Strength", "5"),
            ("{id:llama}", "Strength", "1"),
            // `Rabbit.Variant` is `sparse`, with brown as the default.
            ("{id:rabbit,RabbitType:6}", "RabbitType", "0"),
            // `TropicalFish.Pattern` is `sparse`, with kob as the default; a dye out of range is
            // white.
            ("{id:tropical_fish,Variant:17171968}", "Variant", "17170432"),
            ("{id:pufferfish,PuffState:7}", "PuffState", "2"),
            ("{id:salmon}", "type", "\"medium\""),
            // `Direction.from3DDataValue` takes the remainder without its sign.
            ("{id:shulker,AttachFace:8b}", "AttachFace", "2b"),
            ("{id:shulker,AttachFace:-3b}", "AttachFace", "3b"),
        ] {
            let mut sim = sim();
            let i = load(&mut sim, tag);
            assert_eq!(saved(&sim, i, key), Some(from_snbt(want).unwrap()), "{tag}");
        }
        // A variant that is not in the registry leaves the one the mob was made with.
        let mut sim = sim();
        let i = load(&mut sim, "{id:pig,variant:\"other:warm\",sound_variant:\"minecraft:odd\"}");
        assert_eq!(saved(&sim, i, "variant"), Some(Nbt::String("minecraft:temperate".into())));
        assert_eq!(saved(&sim, i, "sound_variant"), Some(Nbt::String("minecraft:classic".into())));
    }

    #[test]
    fn conversions_go_on() {
        let mut sim = sim();
        let water = sim.default_by_id("minecraft:water").unwrap();
        for y in 1..4 {
            for (x, z) in (-1..3).flat_map(|x| (-1..3).map(move |z| (x, z))) {
                sim.put(Pos::new(x, y, z), water);
            }
        }
        let types = |sim: &Sim| -> Vec<String> {
            sim.entities.iter().filter(|e| e.alive).filter_map(|e| Some(sim.living_by_id(e.uid)?.id.clone())).collect()
        };
        // `InWaterTime` reaches 600, then the conversion takes 300 more and ends below 0.
        let tag = from_snbt("{id:zombie,NoGravity:1b,DrownedConversionTime:3,InWaterTime:600}").unwrap();
        sim.load_entity(&tag, Some([0.5, 1.0, 0.5])).unwrap();
        sim.run(3);
        assert_eq!(types(&sim), ["minecraft:zombie"]);
        sim.run(2);
        assert_eq!(types(&sim), ["minecraft:drowned"]);
        let tag = r#"{id:zombie_villager,ConversionTime:2,VillagerData:{type:"minecraft:snow",profession:"minecraft:mason",level:3},
            Xp:80,active_effects:[{id:"minecraft:weakness",duration:900}]}"#;
        let mut sim = self::sim();
        let i = load(&mut sim, tag);
        assert!(!sim.living(i).has_effect("minecraft:weakness"));
        assert!(sim.living(i).has_effect("minecraft:strength"));
        sim.run(4);
        let v = sim.entities.iter().position(|e| e.alive).unwrap();
        assert_eq!(sim.living(v).id, "minecraft:villager");
        let want = r#"{type:"minecraft:snow",profession:"minecraft:mason",level:3}"#;
        assert_eq!(saved(&sim, v, "VillagerData"), Some(from_snbt(want).unwrap()));
        assert_eq!(saved(&sim, v, "Xp"), Some(Nbt::Int(80)));
    }

    /// `VillagerData.CODEC` fills in what is missing, and any data at all makes it final.
    /// `SimpleContainer.fromItemList` joins stacks.
    #[test]
    fn villagers_read_their_trade() {
        let mut sim = sim();
        let i = load(&mut sim, r#"{id:villager,VillagerData:{profession:"minecraft:cleric",level:-4}}"#);
        let want = r#"{type:"minecraft:plains",profession:"minecraft:cleric",level:1}"#;
        assert_eq!(saved(&sim, i, "VillagerData"), Some(from_snbt(want).unwrap()));
        assert_eq!(saved(&sim, i, "VillagerDataFinalized"), Some(Nbt::Byte(1)));
        assert_eq!(saved(&sim, i, "Offers"), None);
        let i = load(&mut sim, "{id:villager}");
        assert_eq!(saved(&sim, i, "VillagerDataFinalized"), Some(Nbt::Byte(0)));
        let bread = r#"{id:"minecraft:bread",count:40}"#;
        let i = load(&mut sim, &format!("{{id:villager,Inventory:[{bread},{bread}]}}"));
        let want = r#"[{id:"minecraft:bread",count:64},{id:"minecraft:bread",count:16}]"#;
        assert_eq!(saved(&sim, i, "Inventory"), Some(from_snbt(want).unwrap()));
        // 90 is over the 25 that `trading` may reach, but loading does not go through `mergeInt`.
        let i = load(&mut sim, r#"{id:villager,Gossips:[{Target:[I;9,9,9,9],Type:"trading",Value:90}]}"#);
        let e = sim.villager_ext(i).unwrap().gossips.entries();
        assert_eq!(e[0].2, 90);
    }

    #[test]
    fn a_villager_remembers_its_places() {
        let mut sim = sim();
        let place = |d: &str, x: i32| format!(r#"{{value:{{dimension:"minecraft:{d}",pos:[I;{x},1,0]}}}}"#);
        let (home, job, bell) = (place("overworld", 1), place("overworld", 2), place("the_nether", 3));
        let tag = format!(
            r#"{{id:villager,Brain:{{memories:{{"minecraft:home":{home},"minecraft:job_site":{job},"minecraft:meeting_point":{bell}}}}}}}"#
        );
        let i = load(&mut sim, &tag);
        let b = sim.brain_of(i).unwrap();
        assert_eq!(b.get_pos(Memory::Home), Some(Pos::new(1, 1, 0)));
        assert_eq!(b.get_pos(Memory::JobSite), Some(Pos::new(2, 1, 0)));
        assert_eq!(b.get_pos(Memory::MeetingPoint), None);
        assert!(sim.notes().iter().any(|n| n.what.contains("another dimension")));
    }

    /// `Mob.getLootTable`.
    #[test]
    fn a_mob_drops_its_own_loot_table() {
        let drops = |tag: &str| -> Vec<String> {
            let mut sim = sim();
            let i = load(&mut sim, tag);
            let uid = sim.entities[i].uid;
            sim.damage_entity(uid, "minecraft:generic_kill", 1000.0);
            sim.run(1);
            let item = |e: &crate::Entity| match &e.kind {
                crate::EntityKind::Item { stack, .. } => Some(stack.item.clone()),
                _ => None,
            };
            sim.entities.iter().filter_map(item).collect()
        };
        let own = r#"{id:cow,DeathLootTable:"minecraft:blocks/diamond_block"}"#;
        assert_eq!(drops(own), ["minecraft:diamond_block"]);
        assert!(drops("{id:cow}").iter().all(|i| i != "minecraft:diamond_block"));
    }

    /// `AngerManagement.tick` runs once in 20 ticks. Anger at a UUID waits for its entity, falling
    /// all the while.
    #[test]
    fn a_warden_stays_angry() {
        let mut sim = sim();
        let tag =
            "{id:warden,NoGravity:1b,anger:{suspects:[{uuid:[I;1,2,3,4],anger:100},{uuid:[I;9,9,9,9],anger:50}]}}";
        let w = load(&mut sim, tag);
        let uid = sim.entities[w].uid;
        let foe = from_snbt("{id:cow,UUID:[I;1,2,3,4],NoAI:1b}").unwrap();
        let foe = sim.load_entity(&foe, Some([9.5, 5.0, 0.5])).unwrap();
        sim.run(20);
        let w = sim.index_of(uid).unwrap();
        let e = sim.mob_ext::<WardenExt>(w).unwrap();
        assert_eq!(e.anger, [(foe, 99)]);
        assert_eq!(e.by_uuid.iter().map(|a| a.1).collect::<Vec<_>>(), [49]);
        assert_eq!(e.highest, 99);
    }

    /// `AngerManagement.codec`.
    #[test]
    fn a_calm_warden_saves_no_suspects() {
        let mut sim = sim();
        let w = load(&mut sim, "{id:warden,NoGravity:1b}");
        let uid = sim.entities[w].uid;
        let saved = sim.entity_data(uid).unwrap();
        assert_eq!(path(&saved, &["anger"]), Some(&Nbt::Compound(Map::default())));
    }

    /// `Raider.readAdditionalSaveData`: a patrol leader leads the wave it was in, and an id of no
    /// raid is not saved again.
    #[test]
    fn a_raider_goes_on_with_its_raid() {
        let mut sim = sim();
        let player = sim.add_player([0.5, 5.0, 0.5], &crate::PlayerOptions::default());
        sim.create_or_extend_raid(sim.index_of(player).unwrap(), Pos::new(0, 5, 0));
        let leader = load(&mut sim, "{id:pillager,RaidId:1,Wave:2,PatrolLeader:1b}");
        let other = load(&mut sim, "{id:vindicator,RaidId:1,Wave:2}");
        let stray = load(&mut sim, "{id:vindicator,RaidId:7,Wave:2}");
        let uid = |i: usize| sim.entities[i].uid;
        let raid = sim.raid(0);
        assert_eq!((raid.raiders().len(), raid.leader(2)), (2, Some(uid(leader))));
        assert!(raid.raiders().contains(&uid(other)));
        assert_eq!(saved(&sim, other, "RaidId"), Some(Nbt::Int(1)));
        assert_eq!(saved(&sim, stray, "RaidId"), None);
    }

    /// `VariantUtils.readVariant`: an unknown variant leaves the mob with a registered one.
    #[test]
    fn every_registered_variant_is_kept() {
        let mut sim = sim();
        let registries = sim.p.data.spawn_variants.clone();
        if registries.is_empty() {
            return; // Game data from before the variants were dumped.
        }
        let mut kept = 0;
        for (registry, variants) in &registries {
            let mob = registry.trim_start_matches("minecraft:").trim_end_matches("_variant");
            let known = |v: Option<Nbt>| variants.iter().any(|(id, _)| v == Some(Nbt::String(id.clone())));
            for (id, _) in variants {
                let i = load(&mut sim, &format!("{{id:{mob},variant:\"{id}\"}}"));
                assert_eq!(saved(&sim, i, "variant"), Some(Nbt::String(id.clone())), "{mob}");
                kept += 1;
            }
            let i = load(&mut sim, &format!("{{id:{mob},variant:\"example:none\"}}"));
            assert!(known(saved(&sim, i, "variant")), "{mob}");
        }
        assert!(kept >= 34, "only {kept} variants");
    }

    /// The setters that `readAdditionalSaveData` calls bring goals and attributes with them.
    #[test]
    fn loading_sets_the_goals_of_a_state() {
        let mut sim = sim();
        let goals = |sim: &Sim, i: usize, name: &str| -> Vec<i32> {
            let m = sim.mob(i);
            m.goals.goals.iter().chain(&m.targets.goals).filter(|g| g.goal.name() == name).map(|g| g.priority).collect()
        };
        // `Fox.setTargetGoals`: a snow fox goes for fish first.
        let red = load(&mut sim, "{id:fox}");
        assert_eq!(goals(&sim, red, "NearestAttackableTargetGoal"), [4, 4, 6]);
        let snow = load(&mut sim, "{id:fox,Type:snow}");
        assert_eq!(goals(&sim, snow, "NearestAttackableTargetGoal"), [4, 6, 6]);
        let stray = load(&mut sim, "{id:cat}");
        assert_eq!(goals(&sim, stray, "CatAvoidEntityGoal"), [4]);
        let pet = load(&mut sim, "{id:cat,Owner:[I;1,2,3,4]}");
        assert!(goals(&sim, pet, "CatAvoidEntityGoal").is_empty());
        let shy = load(&mut sim, "{id:ocelot}");
        assert_eq!(goals(&sim, shy, "OcelotAvoidEntityGoal"), [4]);
        let tame = load(&mut sim, "{id:ocelot,Trusting:1b}");
        assert!(goals(&sim, tame, "OcelotAvoidEntityGoal").is_empty());
        let trap = load(&mut sim, "{id:skeleton_horse,SkeletonTrap:1b}");
        assert_eq!(goals(&sim, trap, "SkeletonTrapGoal"), [1]);
        let killer = load(&mut sim, "{id:rabbit,RabbitType:99}");
        assert_eq!(sim.living(killer).attributes.value("minecraft:armor"), 8.0);
        assert_eq!(goals(&sim, killer, "MeleeAttackGoal"), [4]);
        // `Wolf.applyTamingSideEffects`, only for one without an owner.
        let health = r#"attributes:[{id:"minecraft:max_health",base:30.0d}]"#;
        let wolf = load(&mut sim, &format!("{{id:wolf,{health}}}"));
        assert_eq!(sim.living(wolf).attributes.value("minecraft:max_health"), 8.0);
        let wolf = load(&mut sim, &format!("{{id:wolf,{health},Owner:[I;1,2,3,4]}}"));
        assert_eq!(sim.living(wolf).attributes.value("minecraft:max_health"), 30.0);
    }

    /// An `EntityReference` outlives the entity, so the owner is known again once it is loaded.
    #[test]
    fn an_absent_owner_is_kept() {
        let mut sim = sim();
        let wolf = load(&mut sim, "{id:wolf,Owner:[I;1,2,3,4],LoveCause:[I;5,6,7,8]}");
        assert!(sim.is_tame(wolf));
        assert_eq!(sim.mob_owner(wolf), None);
        assert_eq!(saved(&sim, wolf, "Owner"), Some(from_snbt("[I;1,2,3,4]").unwrap()));
        assert_eq!(saved(&sim, wolf, "LoveCause"), Some(from_snbt("[I;5,6,7,8]").unwrap()));
        let number = sim.next_entity as i32;
        let owner = load(&mut sim, "{id:zombie,UUID:[I;1,2,3,4]}");
        assert_eq!(sim.mob_owner(wolf), Some(owner));
        assert_eq!(sim.entity_number(owner), number);
        assert_eq!(saved(&sim, wolf, "Owner"), Some(from_snbt("[I;1,2,3,4]").unwrap()));
    }

    #[test]
    fn unwritten_keys_are_named() {
        let mut sim = sim();
        let uid = sim.load_entity(&from_snbt(r#"{id:"minecraft:arrow"}"#).unwrap(), Some([0.0; 3])).unwrap();
        let i = sim.index_of(uid).unwrap();
        let Nbt::Compound(m) = sim.saved_entity(i) else { panic!() };
        assert_eq!(sim.unsaved_keys(i, &m), ["SoundEvent"]);
        let tag = from_snbt(r#"{id:"minecraft:end_crystal",beam_target:[I;1,2,3]}"#).unwrap();
        let uid = sim.load_entity(&tag, Some([0.0; 3])).unwrap();
        let i = sim.index_of(uid).unwrap();
        let Nbt::Compound(m) = sim.saved_entity(i) else { panic!() };
        assert_eq!(m.get("beam_target"), Some(&block_pos(Pos::new(1, 2, 3))));
        assert!(sim.unsaved_keys(i, &m).is_empty());
    }
}
