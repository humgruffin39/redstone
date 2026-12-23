//! `Zombie` and its subclasses `Husk`, `Drowned`, `Frostbite`, `ZombieVillager` and
//! `ZombifiedPiglin`, with `Giant`, the zombie the game never spawns: reinforcements, door
//! breaking on hard, babies and chicken jockeys, turtle egg stomping, drowning into a drowned and
//! freezing into a frostbite (or back into a zombie), ice balls, villager infection and curing,
//! tridents, swimming, and a zombified piglin's anger.

use crate::Sim;
use crate::entity::EntityKind;
use crate::goal_basics;
use crate::living::{DamageSource, EffectInstance, Modifier, Operation, Slot};
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::control::{Operation as MoveOp, rotlerp};
use crate::mob::equipment::DifficultyInstance;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    BreakDoorGoal, HurtByTargetGoal, LookAtPlayerGoal, MoveThroughVillageGoal, MoveToBlock,
    NearestAttackableTargetGoal, RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal, RemoveBlockGoal,
    ResetUniversalAngerTargetGoal, ZombieAttackGoal, bright_outside, item_in_tag,
};
use crate::mob::kinds::villager::{GossipContainer, GossipType, MerchantOffer, Profession, VillagerData, VillagerType};
use crate::mob::util::{reduced_tick_delay, yaw_toward};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, MoveKind, Selector, SpawnReason};
use crate::path::{NavKind, PathType};
use crate::projectile::Throwable;
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// Which of the family a mob is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Zombie,
    Husk,
    Drowned,
    Frostbite,
    ZombieVillager,
    ZombifiedPiglin,
}

impl Variant {
    /// `convertsInWater`, with what `convertsToWhenDrowning` gives.
    pub(crate) fn drowns_into(self) -> Option<&'static str> {
        match self {
            Variant::Zombie => Some("minecraft:drowned"),
            Variant::Husk | Variant::Frostbite => Some("minecraft:zombie"),
            _ => None,
        }
    }

    /// `convertsWhenFreezing`, with what `convertsToWhenFreezing` gives.
    pub(crate) fn freezes_into(self) -> Option<&'static str> {
        match self {
            Variant::Zombie => Some("minecraft:frostbite"),
            Variant::Husk | Variant::Drowned => Some("minecraft:zombie"),
            _ => None,
        }
    }
}

/// `minecraft:zombie`.
#[derive(Debug)]
pub struct Zombie;
/// `minecraft:husk`.
#[derive(Debug)]
pub struct Husk;
/// `minecraft:drowned`.
#[derive(Debug)]
pub struct Drowned;
/// `minecraft:frostbite`.
#[derive(Debug)]
pub struct Frostbite;
/// `minecraft:zombie_villager`.
#[derive(Debug)]
pub struct ZombieVillager;
/// `minecraft:zombified_piglin`.
#[derive(Debug)]
pub struct ZombifiedPiglin;
/// `minecraft:giant`.
#[derive(Debug)]
pub struct Giant;

/// `BuiltInRegistries.VILLAGER_PROFESSION` in registration order, which
/// `initializeZombieVillagerData` draws from.
pub const PROFESSIONS: [&str; 15] = [
    "minecraft:none",
    "minecraft:armorer",
    "minecraft:butcher",
    "minecraft:cartographer",
    "minecraft:cleric",
    "minecraft:farmer",
    "minecraft:fisherman",
    "minecraft:fletcher",
    "minecraft:leatherworker",
    "minecraft:librarian",
    "minecraft:mason",
    "minecraft:nitwit",
    "minecraft:shepherd",
    "minecraft:toolsmith",
    "minecraft:weaponsmith",
];

/// `ConversionTracker`: how long a mob has been afflicted, then how long until it is another.
#[derive(Clone, Debug, Default)]
pub struct ConversionTracker {
    pub affliction_time: i32,
    pub converting: bool,
    pub conversion_time: i32,
}

impl ConversionTracker {
    /// `tick` for a living mob with AI: afflicted for `total` ticks it starts to convert, which
    /// takes 300 more. Returns whether it converts now.
    pub(crate) fn tick(&mut self, afflicted: bool, total: i32) -> bool {
        if !afflicted {
            self.affliction_time = -1;
            self.converting = false;
        } else if self.converting {
            self.conversion_time -= 1;
            return self.conversion_time < 0;
        } else {
            self.affliction_time += 1;
            if self.affliction_time >= total {
                self.start(300);
            }
        }
        false
    }

    /// `startConversion(time)`.
    pub(crate) fn start(&mut self, time: i32) {
        self.conversion_time = time;
        self.converting = true;
    }
}

/// What a zombie keeps: `Zombie`'s fields and those of whichever subclass it is.
#[derive(Clone, Debug, Default)]
pub struct ZombieExt {
    /// `canBreakDoors`.
    pub can_break_doors: bool,
    /// `drowningTracker` (`InWaterTime`, `DrownedConversionTime`) and `freezingTracker`
    /// (`FreezingTime`, `FrostbiteConversionTime`).
    pub drowning: ConversionTracker,
    pub freezing: ConversionTracker,
    /// `RangedZombie.isRanged`: its ranged attack runs.
    pub ranged: bool,
    /// `Drowned.searchingForLand`.
    pub searching_for_land: bool,
    /// `isSwimming`, as a drowned's `updateSwimming` last set it.
    pub swimming: bool,
    /// `ZombieVillager`'s villager data (`DATA_VILLAGER_DATA`), whether it is final, its
    /// `villagerXp`, and the `gossips` and `tradeOffers` it keeps from the villager it was
    /// (`None` when it was never one).
    pub villager_data: VillagerData,
    pub villager_data_finalized: bool,
    pub villager_xp: i32,
    pub gossips: Option<GossipContainer>,
    pub trade_offers: Option<Vec<MerchantOffer>>,
    /// `DATA_CONVERTING_ID`, `villagerConversionTime` and `conversionStarter`.
    pub villager_converting: bool,
    pub villager_conversion_time: i32,
    pub conversion_starter: Option<u64>,
    /// `ZombifiedPiglin.playFirstAngerSoundIn` and `ticksUntilNextAlert`.
    pub play_first_anger_sound_in: i32,
    pub ticks_until_next_alert: i32,
}

impl MobExt for ZombieExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &ZombieExt {
    sim.mob_ext::<ZombieExt>(i).expect("a zombie")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut ZombieExt {
    sim.mob_ext_mut::<ZombieExt>(i).expect("a zombie")
}

/// The family member mob `i` is, if it is one.
pub fn variant_of(sim: &Sim, i: usize) -> Option<Variant> {
    Some(match sim.living(i).info.id {
        "minecraft:zombie" => Variant::Zombie,
        "minecraft:husk" => Variant::Husk,
        "minecraft:drowned" => Variant::Drowned,
        "minecraft:frostbite" => Variant::Frostbite,
        "minecraft:zombie_villager" => Variant::ZombieVillager,
        "minecraft:zombified_piglin" => Variant::ZombifiedPiglin,
        _ => return None,
    })
}

fn variant(sim: &Sim, i: usize) -> Variant {
    variant_of(sim, i).expect("a zombie")
}

/// `ZombieGroupData`: whether it spawns a baby, and whether a baby may ride a chicken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZombieGroupData {
    pub is_baby: bool,
    pub can_spawn_jockey: bool,
}

/// `Turtle.BABY_ON_LAND_SELECTOR`.
pub(crate) fn turtle_baby_on_land(sim: &Sim, _me: Option<usize>, t: usize) -> bool {
    sim.living(t).is_baby() && !sim.is_in_water(t)
}

/// `Drowned.okTarget`: by night anything, by day only what is in water.
fn drowned_ok_target(sim: &Sim, t: Option<usize>) -> bool {
    t.is_some_and(|t| !bright_outside(sim) || sim.is_in_water(t))
}

/// `this::canBreakDoors`.
fn can_break_doors(sim: &Sim, i: usize) -> bool {
    sim.mob_ext::<ZombieExt>(i).is_some_and(|e| e.can_break_doors)
}

impl Sim {
    /// `Zombie.setCanBreakDoors`: with a navigation that walks on ground, it opens doors and
    /// gets (or loses) the door breaking goal at priority 1, for hard only.
    pub fn zombie_set_can_break_doors(&mut self, i: usize, can: bool) {
        let ground = self
            .mob(i)
            .nav
            .as_ref()
            .is_some_and(|n| matches!(n.kind, NavKind::Ground | NavKind::WallClimber | NavKind::Amphibious));
        if ground {
            if ext(self, i).can_break_doors != can {
                ext_mut(self, i).can_break_doors = can;
                if let Some(n) = self.mob_mut(i).nav.as_mut() {
                    n.set_can_open_doors(can);
                }
                if can {
                    // `DOOR_BREAKING_PREDICATE`: hard only.
                    self.mob_mut(i).goals.add(1, BreakDoorGoal::new(|d| d == 3));
                } else {
                    self.remove_goals(i, Selector::Goals, |g| g.name() == "BreakDoorGoal");
                }
            }
        } else if ext(self, i).can_break_doors {
            self.remove_goals(i, Selector::Goals, |g| g.name() == "BreakDoorGoal");
            ext_mut(self, i).can_break_doors = false;
        }
    }

    /// `Zombie.setBaby`: the flag, and the baby speed bonus.
    pub fn zombie_set_baby(&mut self, i: usize, baby: bool) {
        self.mob_mut(i).flag_baby = baby;
        let a = &mut self.living_mut(i).attributes;
        a.remove_modifier("minecraft:movement_speed", "minecraft:baby");
        if baby {
            a.add_modifier(
                "minecraft:movement_speed",
                Modifier { id: "minecraft:baby".into(), amount: 0.5, op: Operation::AddMultipliedBase },
            );
        }
    }

    /// `Zombie.finalizeSpawn` with the type's own parts, for group data `group` (none from a
    /// command or natural spawning); entities it makes go before it in the level.
    pub fn zombie_finalize_spawn(&mut self, i: usize, reason: SpawnReason, group: Option<ZombieGroupData>) {
        let v = variant(self, i);
        let uid = self.entities[i].uid;
        let first_new = self.entities.len();
        let pos = self.entities[i].block_pos();
        if v == Variant::ZombieVillager {
            // `finalizeVillagerType`: the type of the biome.
            let kind = VillagerType::by_biome(&self.rules.biome_id);
            let e = ext_mut(self, i);
            if !e.villager_data_finalized {
                e.villager_data_finalized = true;
                e.villager_data.kind = kind;
            }
        }
        let diff = self.current_difficulty_at(pos);
        self.mob_finalize_spawn(i, reason);
        let special = diff.special_multiplier();
        if reason != SpawnReason::Conversion {
            // RANDOM: `random.nextFloat() < 0.55F * difficultyModifier` on `level.getRandom()`.
            let loot = self.random.next_float() < 0.55 * special;
            self.mob_mut(i).can_pick_up_loot = loot;
        }
        let given = match self.group_data().map(|g| g.kind) {
            Some(GroupKind::Zombie(z)) => Some(z),
            _ => None,
        };
        let group = group.or(given).unwrap_or_else(|| {
            // RANDOM: `getSpawnAsBabyOdds`: `random.nextFloat() < 0.05F`.
            let baby = self.random.next_float() < 0.05;
            ZombieGroupData { is_baby: baby, can_spawn_jockey: true }
        });
        self.start_group(GroupData::new(GroupKind::Zombie(group), None));
        if group.is_baby {
            self.zombie_set_baby(i, true);
            if group.can_spawn_jockey {
                self.zombie_jockey(i, reason);
            }
        }
        let i = self.index_of(uid).expect("the zombie");
        // RANDOM: `random.nextFloat() < difficultyModifier * 0.1F`.
        let doors = self.random.next_float() < special * 0.1;
        self.zombie_set_can_break_doors(i, doors);
        if reason != SpawnReason::Conversion {
            self.zombie_populate_equipment(i, v, &diff);
            self.mob_populate_default_enchantments(i, &diff);
        }
        if self.living(i).item(Slot::Head).is_none() {
            // `SpecialDates.isHalloween()` reads the computer's clock.
            self.note(pos, "a zombie may get a pumpkin on Halloween; the simulator takes it to be another day");
        }
        self.zombie_handle_attributes(i, special, reason);
        match v {
            Variant::Husk => self.husk_finalize(i, reason, &diff),
            Variant::Drowned => self.drowned_finalize(i, reason),
            _ => {}
        }
        self.mob_spawned_after(uid, first_new);
    }

    /// The jockey part of `Zombie.finalizeSpawn` for a baby.
    fn zombie_jockey(&mut self, i: usize, _reason: SpawnReason) {
        // RANDOM: `random.nextFloat() < 0.05` (a double compare) on `level.getRandom()`.
        if (self.random.next_float() as f64) < 0.05 {
            let area = crate::mob::sensing::inflate(&self.entities[i].aabb(), 5.0, 3.0, 5.0);
            // `ENTITY_NOT_BEING_RIDDEN`.
            let chickens: Vec<usize> = self
                .living_in(&area, EntityFilter::Class("Chicken"))
                .into_iter()
                .filter(|&c| {
                    let e = &self.entities[c];
                    e.alive && e.passengers.is_empty() && e.vehicle.is_none()
                })
                .collect();
            if let Some(&c) = chickens.first() {
                let chicken = self.entities[c].uid;
                self.set_chicken_jockey(chicken, true);
                self.entity_start_riding(i, c, false);
            }
        // RANDOM: `random.nextFloat() < 0.05` (a double compare), only when the first fails.
        } else if (self.random.next_float() as f64) < 0.05 {
            let at = self.entities[i].pos;
            let uid = self.entities[i].uid;
            let opts = MobOptions { reason: None, ..Default::default() };
            let Some(cuid) = self.summon_mob("minecraft:chicken", at, &opts) else { return };
            let (Some(c), Some(i)) = (self.index_of(cuid), self.index_of(uid)) else { return };
            // `snapTo(x, y, z, getYRot(), 0)`.
            let yr = self.living(i).y_rot;
            {
                let l = self.living_mut(c);
                l.y_rot = yr;
                l.y_rot_o = yr;
                l.x_rot = 0.0;
                l.x_rot_o = 0.0;
            }
            let kind = self.mob_kind(c);
            self.outside_group(|sim| kind.finalize_spawn(sim, c, SpawnReason::Jockey));
            self.set_chicken_jockey(cuid, true);
            let (Some(c), Some(i)) = (self.index_of(cuid), self.index_of(uid)) else { return };
            self.entity_start_riding(i, c, false);
        }
    }

    /// `populateDefaultEquipmentSlots` of the zombie types.
    fn zombie_populate_equipment(&mut self, i: usize, v: Variant, diff: &DifficultyInstance) {
        match v {
            Variant::Drowned => {
                // RANDOM: `random.nextFloat() > 0.9` (a double compare).
                if (self.random.next_float() as f64) > 0.9 {
                    // RANDOM: `random.nextInt(16)`.
                    let item = if self.random.next_int(16) < 10 { "minecraft:trident" } else { "minecraft:fishing_rod" };
                    let st = self.stack_of(item);
                    self.mob_set_item_slot(i, Slot::MainHand, Some(st));
                }
            }
            Variant::Frostbite => {
                // RANDOM: `random.nextFloat() > 0.75`.
                if self.random.next_float() > 0.75 {
                    let st = self.stack_of("minecraft:ice_ball");
                    self.mob_set_item_slot(i, Slot::MainHand, Some(st));
                }
            }
            Variant::ZombifiedPiglin => {
                // RANDOM: `random.nextInt(20) == 0`.
                let item = if self.random.next_int(20) == 0 { "minecraft:golden_spear" } else { "minecraft:golden_sword" };
                let st = self.stack_of(item);
                self.mob_set_item_slot(i, Slot::MainHand, Some(st));
            }
            _ => {
                self.mob_populate_default_armor(i, diff);
                let chance = if self.difficulty_id() == 3 { 0.05 } else { 0.01 };
                // RANDOM: `random.nextFloat() < (hard ? 0.05F : 0.01F)`.
                if self.random.next_float() < chance {
                    // RANDOM: `random.nextInt(6)`.
                    let item = match self.random.next_int(6) {
                        0 => "minecraft:iron_sword",
                        1 => "minecraft:iron_spear",
                        _ => "minecraft:iron_shovel",
                    };
                    let st = self.stack_of(item);
                    self.mob_set_item_slot(i, Slot::MainHand, Some(st));
                }
            }
        }
    }

    /// `Zombie.handleAttributes`, on the zombie's own generator.
    pub fn zombie_handle_attributes(&mut self, i: usize, special: f32, reason: SpawnReason) {
        let v = variant(self, i);
        // `randomizeReinforcementsChance`.
        if v == Variant::ZombifiedPiglin {
            self.living_mut(i).attributes.set_base("minecraft:spawn_reinforcements", 0.0);
        } else {
            // RANDOM: `this.random.nextDouble() * 0.1F`.
            let c = self.entities[i].random.next_double() * 0.1f32 as f64;
            self.living_mut(i).attributes.set_base("minecraft:spawn_reinforcements", c);
        }
        // RANDOM: `this.random.nextDouble() * 0.05F`.
        let kb = self.entities[i].random.next_double() * 0.05f32 as f64;
        self.living_mut(i).attributes.add_modifier(
            "minecraft:knockback_resistance",
            Modifier { id: "minecraft:random_spawn_bonus".into(), amount: kb, op: Operation::AddValue },
        );
        // RANDOM: `this.random.nextDouble() * 1.5 * difficultyModifier`.
        let follow = self.entities[i].random.next_double() * 1.5 * special as f64;
        if follow > 1.0 {
            self.living_mut(i).attributes.add_modifier(
                "minecraft:follow_range",
                Modifier {
                    id: "minecraft:zombie_random_spawn_bonus".into(),
                    amount: follow,
                    op: Operation::AddMultipliedTotal,
                },
            );
        }
        // RANDOM: `this.random.nextFloat() < difficultyModifier * 0.05F`.
        if self.entities[i].random.next_float() < special * 0.05 {
            // RANDOM: `this.random.nextDouble() * 0.25 + 0.5`, then `nextDouble() * 3.0 + 1.0`.
            let r = self.entities[i].random.next_double() * 0.25 + 0.5;
            let h = self.entities[i].random.next_double() * 3.0 + 1.0;
            let a = &mut self.living_mut(i).attributes;
            a.add_modifier(
                "minecraft:spawn_reinforcements",
                Modifier { id: "minecraft:leader_zombie_bonus".into(), amount: r, op: Operation::AddValue },
            );
            a.add_modifier(
                "minecraft:max_health",
                Modifier { id: "minecraft:leader_zombie_bonus".into(), amount: h, op: Operation::AddMultipliedTotal },
            );
            if !matches!(reason, SpawnReason::Conversion | SpawnReason::Load | SpawnReason::DimensionTravel) {
                let max = self.living(i).max_health();
                self.living_mut(i).set_health(max);
            }
            self.zombie_set_can_break_doors(i, true);
        }
    }

    /// `Husk.finalizeSpawn` after `Zombie`'s: a second loot draw, and on a natural spawn with
    /// room for one, now and then a camel husk with a parched on it.
    fn husk_finalize(&mut self, i: usize, reason: SpawnReason, diff: &DifficultyInstance) {
        let special = diff.special_multiplier();
        if reason != SpawnReason::Conversion {
            // RANDOM: `random.nextFloat() < 0.55F * difficultyModifier`.
            let loot = self.random.next_float() < 0.55 * special;
            self.mob_mut(i).can_pick_up_loot = loot;
        }
        // `triedToSpawnCamelHusk = spawnReason != NATURAL`.
        if reason != SpawnReason::Natural {
            return;
        }
        let p = self.entities[i].block_pos();
        // `CAMEL_HUSK.getSpawnAABB`: 1.7 wide, 2.375 high (`Camel`'s dimensions).
        let (w, h) = (1.7f32 as f64 / 2.0, 2.375f32 as f64);
        let (cx, cz) = (p.x as f64 + 0.5, p.z as f64 + 0.5);
        let b = [cx - w, p.y as f64, cz - w, cx + w, p.y as f64 + h, cz + w];
        let ctx = crate::projectile::empty_ctx();
        if !self.no_collision(&b, &ctx) {
            return;
        }
        // RANDOM: `random.nextFloat() < 0.1F`.
        if self.random.next_float() >= 0.1 {
            return;
        }
        let st = self.stack_of("minecraft:iron_spear");
        self.mob_set_item_slot(i, Slot::MainHand, Some(st));
        let uid = self.entities[i].uid;
        let at = self.entities[i].pos;
        let opts = MobOptions { reason: Some(reason), ..Default::default() };
        let Some(camel) = self.summon_mob("minecraft:camel_husk", at, &opts) else { return };
        let (Some(c), Some(i)) = (self.index_of(camel), self.index_of(uid)) else { return };
        self.entity_start_riding(i, c, true);
        let opts = MobOptions { reason: Some(reason), ..Default::default() };
        if let Some(parched) = self.summon_mob("minecraft:parched", at, &opts)
            && let (Some(pi), Some(c)) = (self.index_of(parched), self.index_of(camel))
        {
            self.entity_start_riding(pi, c, false);
        }
    }

    /// `Drowned.finalizeSpawn` after `Zombie`'s: a nautilus shell now and then, and a
    /// zombie nautilus to ride for some with a trident.
    fn drowned_finalize(&mut self, i: usize, reason: SpawnReason) {
        if self.living(i).item(Slot::OffHand).is_none() {
            // RANDOM: `level.getRandom().nextFloat() < 0.03F`.
            if self.random.next_float() < 0.03 {
                let st = self.stack_of("minecraft:nautilus_shell");
                self.mob_set_item_slot(i, Slot::OffHand, Some(st));
                self.mob_set_guaranteed_drop(i, Slot::OffHand);
            }
        }
        if matches!(reason, SpawnReason::Natural | SpawnReason::Structure)
            && self.living(i).item(Slot::MainHand).is_some_and(|s| s.item == "minecraft:trident")
        {
            // RANDOM: `level.getRandom().nextFloat() < 0.5F`.
            let ride = self.random.next_float() < 0.5;
            let p = self.entities[i].block_pos();
            if ride && !self.living(i).is_baby() && !self.biome_is(p, "minecraft:more_frequent_drowned_spawns", "whether a drowned rides") {
                let uid = self.entities[i].uid;
                let at = self.entities[i].pos;
                let opts = MobOptions { reason: None, persistent: reason == SpawnReason::Structure, ..Default::default() };
                let Some(n) = self.summon_mob("minecraft:zombie_nautilus", at, &opts) else { return };
                let (Some(k), Some(i)) = (self.index_of(n), self.index_of(uid)) else { return };
                let yr = self.living(i).y_rot;
                self.living_mut(k).y_rot = yr;
                self.living_mut(k).x_rot = 0.0;
                let kind = self.mob_kind(k);
                self.outside_group(|sim| kind.finalize_spawn(sim, k, reason));
                if let (Some(k), Some(i)) = (self.index_of(n), self.index_of(uid)) {
                    self.entity_start_riding(i, k, false);
                }
            }
        }
    }

    /// `Zombie.hurtServer`'s reinforcements: on hard, when the draw on its chance comes up, a
    /// zombie of its type in a spot 7 to 40 blocks off along each axis.
    fn zombie_call_reinforcements(&mut self, i: usize, src: &DamageSource) {
        let mut target = self.mob_target(i);
        if target.is_none()
            && let Some(by) = src.causing.and_then(|u| self.met(u))
            && self.is_living(by)
        {
            target = Some(by);
        }
        let Some(target) = target else { return };
        if self.difficulty_id() != 3 {
            return;
        }
        let chance = self.living(i).attributes.value("minecraft:spawn_reinforcements");
        // RANDOM: `this.random.nextFloat() < getAttributeValue(SPAWN_REINFORCEMENTS_CHANCE)`.
        if (self.entities[i].random.next_float() as f64) >= chance {
            return;
        }
        // `ServerLevel.isSpawningMonsters`.
        if !self.rule_on("spawn_mobs", true) || !self.rule_on("spawn_monsters", true) {
            return;
        }
        let uid = self.entities[i].uid;
        let target_uid = self.entities[target].uid;
        let id = self.living(i).info.id;
        let p = self.entities[i].block_pos();
        let (x, y, z) = (self.entities[i].pos[0].floor() as i32, self.entities[i].pos[1].floor() as i32, self.entities[i].pos[2].floor() as i32);
        // `type.create(level, REINFORCEMENT)`: its constructor's draws, before the search.
        let opts = MobOptions { reason: None, ..Default::default() };
        let Some(r_uid) = self.summon_mob(id, self.entities[i].pos, &opts) else { return };
        let mut placed = false;
        for _ in 0..50 {
            let Some(i) = self.index_of(uid) else { break };
            let r = &mut self.entities[i].random;
            // RANDOM: `Mth.nextInt(random, 7, 40) * Mth.nextInt(random, -1, 1)` for x, y, then z.
            let mut off = [0; 3];
            for o in &mut off {
                let a = r.next_int(34) + 7;
                let b = r.next_int(3) - 1;
                *o = a * b;
            }
            let spot = Pos::new(x + off[0], y + off[1], z + off[2]);
            if !self.zombie_spawn_position_ok(id, spot) || !self.zombie_spawn_rules(id, spot) {
                continue;
            }
            let Some(ri) = self.index_of(r_uid) else { break };
            let at = [spot.x as f64, spot.y as f64, spot.z as f64];
            self.set_entity_pos(ri, at);
            self.entities[ri].old_pos = at;
            if self.player_within(at, 7.0) {
                continue;
            }
            let b = self.entities[ri].aabb();
            let ctx = self.coll_ctx(ri);
            let liquids_ok = id == "minecraft:drowned" || !self.contains_any_liquid(&b);
            if self.zombie_unobstructed(ri) && self.no_collision(&b, &ctx) && liquids_ok {
                let t = self.index_of(target_uid);
                self.mob_set_target(ri, t);
                let kind = self.mob_kind(ri);
                kind.finalize_spawn(self, ri, SpawnReason::Reinforcement);
                if let Some(i) = self.index_of(uid) {
                    let a = &mut self.living_mut(i).attributes;
                    let existing =
                        a.modifier("minecraft:spawn_reinforcements", "minecraft:reinforcement_caller_charge").map_or(0.0, |m| m.amount);
                    a.add_modifier(
                        "minecraft:spawn_reinforcements",
                        Modifier {
                            id: "minecraft:reinforcement_caller_charge".into(),
                            amount: existing - 0.05,
                            op: Operation::AddValue,
                        },
                    );
                }
                if let Some(ri) = self.index_of(r_uid) {
                    self.living_mut(ri).attributes.add_modifier(
                        "minecraft:spawn_reinforcements",
                        Modifier {
                            id: "minecraft:reinforcement_callee_charge".into(),
                            amount: -0.05f32 as f64,
                            op: Operation::AddValue,
                        },
                    );
                }
                // `addFreshEntityWithPassengers`: it joins the level now, last.
                if let Some(ri) = self.index_of(r_uid) {
                    let e = self.entities.remove(ri);
                    self.entities.push(e);
                }
                self.chance(p, "a hurt zombie called a reinforcement, by chance");
                placed = true;
                break;
            }
        }
        if !placed && let Some(ri) = self.index_of(r_uid) {
            // Made but never added to the level.
            self.entities.remove(ri);
        }
    }

    /// `level.hasNearbyAlivePlayer(x, y, z, range)`.
    fn player_within(&self, at: [f64; 3], range: f64) -> bool {
        self.player_indices().into_iter().any(|j| {
            let p = self.entities[j].pos;
            let d = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
            !self.is_spectator(j) && self.is_alive(j) && d < range * range
        })
    }

    /// `Level.isUnobstructed(entity)`: no other entity that blocks building (a living one, a
    /// boat, a minecart, primed TNT, a falling block) meets its box.
    fn zombie_unobstructed(&self, i: usize) -> bool {
        let b = self.entities[i].aabb();
        let uid = self.entities[i].uid;
        !self.entities.iter().any(|e| {
            e.alive
                && e.uid != uid
                && matches!(
                    e.kind,
                    EntityKind::Living(_)
                        | EntityKind::FallingBlock { .. }
                        | EntityKind::Minecart(_)
                        | EntityKind::PrimedTnt { .. }
                        | EntityKind::Boat(_)
                )
                && crate::entity::intersects(&b, &e.aabb())
        })
    }

    /// `SpawnPlacements.isSpawnPositionOk`: `ON_GROUND` for the zombies (a block below it may
    /// spawn on, the two blocks it fills empty), `IN_WATER` for a drowned; inside the world
    /// border.
    fn zombie_spawn_position_ok(&self, id: &str, pos: Pos) -> bool {
        if !self.border.contains_block(pos) {
            return false;
        }
        if id == "minecraft:drowned" {
            let water = self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
            return water && !self.conductor_at(pos.above());
        }
        let below = self.get(pos.below());
        // `isValidSpawn`: by default a sturdy top face and a light under 14.
        let valid = self.sturdy_at(pos.below(), rdk_core::Dir::Up)
            && (self.p.data.states[below as usize].light as i32) < 14
            && !self.id_is(below, "minecraft:barrier");
        let empty = |p: Pos| {
            let s = self.get(p);
            let info = self.p.info(s);
            // `isValidEmptySpawnBlock`: not a full collision block, no signal, no fluid, not
            // `#prevent_mob_spawning_inside`.
            self.p.data.boxes(s).iter().all(|b| *b != [0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
                && !self.signal_source(s)
                && self.fluid_at(p).is_none()
                && !info.has_tag("minecraft:prevent_mob_spawning_inside")
        };
        valid && empty(pos) && empty(pos.above())
    }

    /// `SpawnPlacements.checkSpawnRules` for a reinforcement: `checkMonsterSpawnRules` (its
    /// darkness check draws on the level's generator) and the type's own.
    fn zombie_spawn_rules(&mut self, id: &str, pos: Pos) -> bool {
        if self.difficulty_id() == 0 {
            return false;
        }
        match id {
            "minecraft:zombified_piglin" => !self.id_is(self.get(pos.below()), "minecraft:nether_wart_block"),
            "minecraft:drowned" => {
                // `checkDrownedSpawnRules`: water below, then the darkness, water here; a
                // reinforcement that may spawn passes.
                let water_below = self.fluid_at(pos.below()).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
                if !water_below {
                    return false;
                }
                self.monster_dark_enough_to_spawn(pos)
                    && self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
            }
            "minecraft:frostbite" => self.check_spawn_rules(id, SpawnReason::Reinforcement, pos),
            _ => {
                // `checkMobSpawnRules` comes after the darkness: the block below is valid.
                let dark = self.monster_dark_enough_to_spawn(pos);
                let ok = dark && self.zombie_spawn_position_ok("minecraft:zombie", pos);
                if id == "minecraft:husk" { ok && self.can_see_sky(pos) } else { ok }
            }
        }
    }

    /// `ZombieVillager.startConverting(player, time)`: weakness goes, strength for the time,
    /// and the cure is under way.
    pub fn zombie_villager_start_converting(&mut self, i: usize, player: Option<u64>, time: i32) {
        {
            let e = ext_mut(self, i);
            e.conversion_starter = player;
            e.villager_conversion_time = time;
            e.villager_converting = true;
        }
        self.living_remove_effect(i, "minecraft:weakness");
        let amp = (self.difficulty_id() - 1).min(0);
        self.living_add_effect(i, EffectInstance::new("minecraft:strength", time, amp));
        // `broadcastEntityEvent(16)`: the cure sound and its draws are the clients'.
    }

    /// `ZombieVillager.mobInteract` with a golden apple: given by `player` to a zombie
    /// villager with weakness, the cure starts with a drawn time. Returns whether the apple
    /// is used.
    pub fn cure_zombie_villager(&mut self, uid: u64, player: Option<u64>) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if variant_of(self, i) != Some(Variant::ZombieVillager) || !self.living(i).has_effect("minecraft:weakness") {
            return false;
        }
        // RANDOM: `this.random.nextInt(2401) + 3600`.
        let time = self.entities[i].random.next_int(2401) + 3600;
        self.zombie_villager_start_converting(i, player, time);
        let p = self.entities[i].block_pos();
        self.chance(p, "a zombie villager's cure takes a time drawn by chance");
        true
    }

    /// `ZombieVillager.getConversionProgress`: 1, and now and then more for the curing blocks
    /// near it.
    fn zombie_villager_conversion_progress(&mut self, i: usize) -> i32 {
        let mut amount = 1;
        // RANDOM: `this.random.nextFloat() < 0.01F`.
        if self.entities[i].random.next_float() < 0.01 {
            let mut count = 0;
            let p = self.entities[i].pos;
            let (x0, y0, z0) = (p[0] as i32, p[1] as i32, p[2] as i32);
            'x: for xx in x0 - 4..x0 + 4 {
                for yy in y0 - 4..y0 + 4 {
                    for zz in z0 - 4..z0 + 4 {
                        if count >= 14 {
                            break 'x;
                        }
                        let s = self.get(Pos::new(xx, yy, zz));
                        if self.p.info(s).has_tag("minecraft:speeds_up_zombie_villager_curing") {
                            // RANDOM: `this.random.nextFloat() < 0.3F`.
                            if self.entities[i].random.next_float() < 0.3 {
                                amount += 1;
                            }
                            count += 1;
                        }
                    }
                }
            }
        }
        amount
    }

    /// `ZombieVillager.finishConversion`: back into a villager that keeps its villager data,
    /// gossip, trades and experience; a player who cured it is liked for it.
    fn zombie_villager_finish_conversion(&mut self, i: usize) {
        let from = self.entities[i].uid;
        let p = self.entities[i].block_pos();
        let Some(t) = self.mob_convert_to(i, "minecraft:villager", false, false) else { return };
        let to = self.entities[t].uid;
        let Some(i) = self.index_of(from) else { return };
        // `dropPreservedEquipment`: what is kept (chance over 1) without the curse of binding
        // drops; what has the curse goes into the villager's inventory at the slot's index.
        let mut kept: Vec<(usize, Stack)> = Vec::new();
        for slot in Slot::ALL {
            let Some(st) = self.living(i).item(slot).cloned().filter(|s| s.count > 0) else { continue };
            if self.ench_has(&st, "minecraft:prevent_armor_change") {
                // `EquipmentSlot.getIndex`.
                let index = match slot {
                    Slot::MainHand | Slot::Feet | Slot::Body | Slot::Saddle => 0,
                    Slot::OffHand | Slot::Legs => 1,
                    Slot::Chest => 2,
                    Slot::Head => 3,
                };
                kept.push((index, st));
            } else if self.mob(i).drop_chances[slot as usize] > 1.0 {
                self.living_mut(i).equipment[slot as usize] = None;
                self.mob_spawn_at_location(i, st, 0.0);
            }
        }
        if kept.iter().enumerate().any(|(n, a)| kept[..n].iter().any(|b| b.0 == a.0)) {
            // The slots come from a `HashSet`, whose order is the enum constants' identity hashes.
            self.chance(p, "two cursed items a cured zombie villager wears go into one inventory slot, in an order that is not fixed");
        }
        let Some(t) = self.index_of(to) else { return };
        for (index, st) in kept {
            self.villager_ext_mut(t).inventory.items[index] = Some(st);
        }
        let z = ext(self, i).clone();
        self.villager_ext_mut(t).finalized = z.villager_data_finalized;
        self.villager_set_data(t, z.villager_data);
        if let Some(g) = z.gossips {
            // `setGossips`: `putAll` into the new villager's empty container.
            self.villager_ext_mut(t).gossips = g;
        }
        if let Some(o) = z.trade_offers {
            self.villager_ext_mut(t).offers = Some(o);
        }
        self.villager_ext_mut(t).xp = z.villager_xp;
        let kind = self.mob_kind(t);
        kind.finalize_spawn(self, t, SpawnReason::Conversion);
        let Some(t) = self.index_of(to) else { return };
        self.villager_refresh_brain(t);
        // `onReputationEvent(ZOMBIE_VILLAGER_CURED, player, villager)`, for a player who is here.
        if let Some(player) = z.conversion_starter.filter(|&u| self.index_of(u).is_some_and(|k| self.is_player(k))) {
            let g = &mut self.villager_ext_mut(t).gossips;
            g.add(player, GossipType::MajorPositive, 20);
            g.add(player, GossipType::MinorPositive, 25);
        }
        self.living_add_effect(t, EffectInstance::new("minecraft:nausea", 200, 0));
        self.mob_finish_conversion(from, to);
    }

    /// The end of `Zombie.tick`: the drowning and then the freezing `ConversionTracker.tick`.
    fn zombie_conversions_tick(&mut self, i: usize, v: Variant) {
        if self.mob(i).no_ai {
            return;
        }
        if let Some(to) = v.drowns_into().filter(|_| self.is_alive(i)) {
            let afflicted = self.entities[i].eye_in_water;
            if ext_mut(self, i).drowning.tick(afflicted, 600) {
                self.zombie_convert(i, to);
                return;
            }
        }
        if let Some(to) = v.freezes_into().filter(|_| self.is_alive(i)) {
            let afflicted = self.freezes_in_powder_snow(i);
            if ext_mut(self, i).freezing.tick(afflicted, 140) {
                self.zombie_convert(i, to);
            }
        }
    }

    /// `isInPowderSnow && !isWearingFreezeImmuneWearables()`, which freezes a zombie or a
    /// skeleton into another.
    pub(crate) fn freezes_in_powder_snow(&self, i: usize) -> bool {
        self.living(i).in_powder_snow && !self.wears_freeze_immune(i)
    }

    /// `ConversionTracker.doConversion`: into a `to_id` that keeps its equipment, then
    /// `handleAttributes` for the conversion.
    fn zombie_convert(&mut self, i: usize, to_id: &str) {
        let from = self.entities[i].uid;
        let Some(t) = self.mob_convert_to(i, to_id, true, true) else { return };
        let to = self.entities[t].uid;
        let pos = self.entities[t].block_pos();
        let special = self.current_difficulty_at(pos).special_multiplier();
        self.zombie_handle_attributes(t, special, SpawnReason::Conversion);
        self.mob_finish_conversion(from, to);
    }

    /// `Zombie.convertVillagerToZombieVillager`: the villager turns into a zombie villager,
    /// with group data that is not a baby and may be a jockey. Returns whether it did.
    pub fn convert_villager_to_zombie_villager(&mut self, villager: usize) -> bool {
        let from = self.entities[villager].uid;
        // `villager.getOffers()` makes the villager's trades if it has none yet. The game asks
        // after the zombie villager's `finalizeSpawn`, but the trades draw only from their trade
        // sets' sequences, so asking first changes nothing.
        let offers = self.villager_offers(villager);
        let finalized = self.villager_ext(villager).is_some_and(|e| e.finalized);
        let data = self.villager_data(villager);
        let gossips = self.villager_ext(villager).map(|e| e.gossips.clone()).unwrap_or_default();
        let xp = self.villager_xp(villager);
        let Some(t) = self.mob_convert_to(villager, "minecraft:zombie_villager", true, true) else { return false };
        let to = self.entities[t].uid;
        ext_mut(self, t).villager_data_finalized = finalized;
        self.zombie_finalize_spawn(
            self.index_of(to).expect("the zombie villager"),
            SpawnReason::Conversion,
            Some(ZombieGroupData { is_baby: false, can_spawn_jockey: true }),
        );
        if let Some(t) = self.index_of(to) {
            let e = ext_mut(self, t);
            // `setVillagerData`: a new profession forgets the trades, which are set next anyway.
            e.villager_data = data;
            e.gossips = Some(gossips);
            e.trade_offers = Some(offers);
            e.villager_xp = xp;
        }
        self.mob_finish_conversion(from, to);
        true
    }

    /// `ZombifiedPiglin.alertOthers`: the zombified piglins near it with no target take its
    /// target.
    fn zombified_piglin_alert_others(&mut self, i: usize) {
        let Some(t) = self.mob_target(i) else { return };
        let within = self.living(i).attributes.value("minecraft:follow_range");
        let p = self.entities[i].pos;
        let unit = [p[0], p[1], p[2], p[0] + 1.0, p[1] + 1.0, p[2] + 1.0];
        let area = crate::mob::sensing::inflate(&unit, within, 10.0, within);
        let tu = self.entities[t].uid;
        for o in self.living_in(&area, EntityFilter::Class("ZombifiedPiglin")) {
            if o == i || self.is_spectator(o) || self.mob_target(o).is_some() {
                continue;
            }
            let t = self.index_of(tu);
            if t.is_some_and(|t| self.is_allied_to(o, t)) {
                continue;
            }
            self.mob_set_target(o, t);
        }
    }
}

/// `ZombieAttackTurtleEggGoal.playDestroyProgressSound`, which a silent zombie does not make.
fn destroy_egg_sound(sim: &mut Sim, me: usize, _at: Pos) {
    if !sim.living(me).silent {
        // RANDOM: `0.9F + Zombie.this.random.nextFloat() * 0.2F`, the sound's pitch.
        sim.entities[me].random.next_float();
    }
}

/// `ZombieAttackTurtleEggGoal.playBreakSound`, which a silent zombie does not make.
fn break_egg_sound(sim: &mut Sim, me: usize, _at: Pos) {
    if !sim.living(me).silent {
        // RANDOM: `0.9F + level.getRandom().nextFloat() * 0.2F`, the sound's pitch.
        sim.random.next_float();
    }
}

/// The parts every zombie type shares, by variant.
fn register_goals(v: Variant, sim: &mut Sim, i: usize) {
    let mut turtle_egg = RemoveBlockGoal::new("minecraft:turtle_egg", 1.0, 3);
    turtle_egg.base.accepted_distance = 1.14;
    turtle_egg.play_destroy_progress_sound = destroy_egg_sound;
    turtle_egg.play_break_sound = break_egg_sound;
    let sea_level = sim.dimension_type().sea_level;
    let m = sim.mob_mut(i);
    m.goals.add(4, ZombieAttackTurtleEggGoal(turtle_egg));
    m.goals.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
    m.goals.add(8, RandomLookAroundGoal::new());
    // `addBehaviourGoals`.
    match v {
        Variant::Drowned => {
            m.goals.add(1, DrownedGoToWaterGoal { wanted: [0.0; 3], speed_modifier: 1.0 });
            m.goals.add(2, DrownedTridentAttackGoal { base: RangedAttackGoal::new(1.0, 40, 10.0) });
            m.goals.add(2, DrownedAttackGoal { base: ZombieAttackGoal::new(1.0, false) });
            let beach = MoveToBlock::with(1.0, 8, 2);
            m.goals.add(5, DrownedGoToBeachGoal { base: beach });
            m.goals.add(6, DrownedSwimUpGoal { speed_modifier: 1.0, sea_level, stuck: false });
            m.goals.add(7, RandomStrollGoal::new(1.0));
            m.targets.add(1, HurtByTargetGoal::new(vec!["Drowned"]).set_alert_others(vec!["minecraft:zombified_piglin"]));
            m.targets.add(
                2,
                NearestAttackableTargetGoal::with(
                    EntityFilter::Player,
                    10,
                    true,
                    false,
                    Some(|sim, _, t| drowned_ok_target(sim, Some(t))),
                ),
            );
            m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractVillager"), false));
            m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("IronGolem"), true));
            m.targets.add(3, NearestAttackableTargetGoal::with(EntityFilter::Class("Axolotl"), 10, true, false, None));
            m.targets.add(
                5,
                NearestAttackableTargetGoal::with(EntityFilter::Class("Turtle"), 10, true, false, Some(turtle_baby_on_land)),
            );
        }
        Variant::Frostbite => {
            m.goals.add(1, FrostbiteRangedAttackGoal::new());
            m.goals.add(2, ZombieAttackGoal::with_interval(1.0, false, 30));
            m.goals.add(3, RandomStrollGoal::new(1.0));
            m.targets.add(1, HurtByTargetGoal::new(Vec::new()).set_alert_others(vec!["minecraft:zombified_piglin"]));
            m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
            m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractVillager"), false));
            m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("IronGolem"), true));
            m.targets.add(
                5,
                NearestAttackableTargetGoal::with(EntityFilter::Class("Turtle"), 10, true, false, Some(turtle_baby_on_land)),
            );
        }
        Variant::ZombifiedPiglin => {
            m.goals.add(1, SpearUseGoal::new(1.0, 1.0, 10.0, 2.0));
            m.goals.add(2, ZombieAttackGoal::new(1.0, false));
            m.goals.add(7, RandomStrollGoal::water_avoiding(1.0));
            m.targets.add(1, HurtByTargetGoal::new(Vec::new()).set_alert_others(Vec::new()));
            m.targets.add(
                2,
                NearestAttackableTargetGoal::with(
                    EntityFilter::Player,
                    10,
                    true,
                    false,
                    Some(|sim, me, t| me.is_some_and(|me| sim.neutral_angry_at(me, t))),
                ),
            );
            m.targets.add(3, ResetUniversalAngerTargetGoal::new(true));
        }
        _ => {
            m.goals.add(2, SpearUseGoal::new(1.0, 1.0, 10.0, 2.0));
            m.goals.add(3, ZombieAttackGoal::new(1.0, false));
            m.goals.add(6, MoveThroughVillageGoal::new(1.0, true, 4, can_break_doors));
            m.goals.add(7, RandomStrollGoal::water_avoiding(1.0));
            m.targets.add(1, HurtByTargetGoal::new(Vec::new()).set_alert_others(vec!["minecraft:zombified_piglin"]));
            m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
            m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractVillager"), false));
            m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("IronGolem"), true));
            m.targets.add(
                5,
                NearestAttackableTargetGoal::with(EntityFilter::Class("Turtle"), 10, true, false, Some(turtle_baby_on_land)),
            );
        }
    }
}

/// `Zombie.hurtServer`.
fn hurt(sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
    if !sim.living_hurt_server(i, src, amount) {
        return false;
    }
    if sim.is_living(i) && sim.entities[i].alive {
        sim.zombie_call_reinforcements(i, src);
    }
    true
}

/// `doHurtTarget` of the zombie types.
fn do_hurt_target(v: Variant, sim: &mut Sim, i: usize, target: usize) -> bool {
    let tuid = sim.entities[target].uid;
    if !sim.mob_do_hurt_target_default(i, target) {
        return false;
    }
    let pos = sim.entities[i].block_pos();
    let difficulty = sim.current_difficulty_at(pos).effective;
    let Some(target) = sim.index_of(tuid) else { return true };
    // `Zombie.doHurtTarget`.
    if sim.living(i).item(Slot::MainHand).is_none() && sim.on_fire(i) {
        // RANDOM: `this.random.nextFloat() < difficulty * 0.3F`.
        if sim.entities[i].random.next_float() < difficulty * 0.3 {
            // `igniteForSeconds(2 * (int)difficulty)`.
            sim.ignite(target, 2 * difficulty as i32 * 20);
        }
    }
    // `Husk.doHurtTarget`.
    if v == Variant::Husk && sim.living(i).item(Slot::MainHand).is_none() && sim.is_living(target) {
        sim.living_add_effect(target, EffectInstance::new("minecraft:hunger", 140 * difficulty as i32, 0));
    }
    // `Frostbite.doHurtTarget`.
    if v == Variant::Frostbite && sim.is_living(target) {
        sim.living_add_effect(target, EffectInstance::new("minecraft:freezing", 60, 0));
    }
    true
}

/// `Zombie.killedEntity`: on normal or hard a villager killed turns (on normal, half the time).
fn killed_entity(sim: &mut Sim, i: usize, victim: usize) -> bool {
    let d = sim.difficulty_id();
    if (d == 2 || d == 3) && sim.entity_is_class(victim, "Villager") {
        // RANDOM: `this.random.nextBoolean()`, on normal only.
        if d != 3 && sim.entities[i].random.next_bool() {
            return true;
        }
        if sim.convert_villager_to_zombie_villager(victim) {
            return false;
        }
    }
    true
}

macro_rules! zombie_kind {
    ($t:ty, $v:expr, $baby_eye:expr) => {
        impl MobKind for $t {
            fn register_goals(&self, sim: &mut Sim, i: usize) {
                register_goals($v, sim, i);
            }

            fn construct(&self, sim: &mut Sim, i: usize) {
                match $v {
                    Variant::Drowned => sim.mob_mut(i).set_malus(PathType::Water, 0.0),
                    Variant::Frostbite => {
                        sim.mob_mut(i).set_malus(PathType::PowderSnow, 0.0);
                        sim.mob_mut(i).set_malus(PathType::OnTopOfPowderSnow, 0.0);
                    }
                    Variant::ZombifiedPiglin => sim.mob_mut(i).set_malus(PathType::Lava, 8.0),
                    _ => {}
                }
            }

            fn define_synched_data(&self, sim: &mut Sim, i: usize) {
                let mut e = ZombieExt::default();
                if $v == Variant::ZombieVillager {
                    // RANDOM: `BuiltInRegistries.VILLAGER_PROFESSION.getRandom(random)`:
                    // `nextInt(15)` on the new entity's generator.
                    let k = sim.entities[i].random.next_int(PROFESSIONS.len() as i32) as usize;
                    e.villager_data = VillagerData { profession: Profession::ALL[k], ..VillagerData::default() };
                    e.villager_conversion_time = -1;
                }
                sim.mob_mut(i).ext = Some(Box::new(e));
            }

            fn new_ext(&self) -> Option<Box<dyn MobExt>> {
                Some(Box::new(ZombieExt::default()))
            }

            fn nav_kind(&self) -> NavKind {
                if $v == Variant::Drowned { NavKind::Amphibious } else { NavKind::Ground }
            }

            fn move_kind(&self) -> MoveKind {
                if $v == Variant::Drowned { MoveKind::Custom } else { MoveKind::Default }
            }

            fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
                sim.zombie_finalize_spawn(i, reason, None);
            }

            fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
                hurt(sim, i, src, amount)
            }

            fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
                do_hurt_target($v, sim, i, target)
            }

            fn killed_entity(&self, sim: &mut Sim, i: usize, victim: usize, _src: &DamageSource) -> bool {
                killed_entity(sim, i, victim)
            }

            fn tick_pre(&self, sim: &mut Sim, i: usize) {
                match $v {
                    Variant::ZombieVillager => zombie_villager_tick(sim, i),
                    _ => {}
                }
            }

            fn tick_post(&self, sim: &mut Sim, i: usize) {
                sim.zombie_conversions_tick(i, $v);
            }

            fn update_swimming(&self, sim: &mut Sim, i: usize) {
                if $v == Variant::Drowned {
                    // `Drowned.updateSwimming`.
                    let swim = !sim.mob(i).no_ai && drowned_under_water(sim, i) && drowned_wants_to_swim(sim, i);
                    ext_mut(sim, i).swimming = swim;
                }
            }

            fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
                if $v == Variant::ZombifiedPiglin {
                    zombified_piglin_server_ai_step(sim, i);
                }
            }

            fn set_target(&self, sim: &mut Sim, i: usize, target: Option<usize>) {
                // `ZombifiedPiglin.setTarget`: the anger sounds' delays, then `Mob.setTarget`.
                if $v == Variant::ZombifiedPiglin && sim.mob_target(i).is_none() && target.is_some() {
                    let r = &mut sim.entities[i].random;
                    // RANDOM: `FIRST_ANGER_SOUND_DELAY.sample(random)` (0 to 20), then
                    // `ALERT_INTERVAL.sample(random)` (80 to 120).
                    let first = r.next_int_between(0, 20);
                    let alert = r.next_int_between(80, 120);
                    let e = ext_mut(sim, i);
                    e.play_first_anger_sound_in = first;
                    e.ticks_until_next_alert = alert;
                }
                sim.mob_set_target_default(i, target);
            }

            fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
                if $v == Variant::ZombifiedPiglin {
                    // RANDOM: `PERSISTENT_ANGER_TIME.sample(this.random)`: 400 to 780.
                    let t = sim.entities[i].random.next_int_between(400, 780);
                    sim.neutral_set_time_to_remain_angry(i, t as i64);
                } else {
                    let p = sim.entities[i].block_pos();
                    sim.note(p, "this neutral mob's anger time is not copied");
                }
            }

            /// `Zombie.onOffspringSpawnedFromEgg`: whether the baby picks things up.
            fn offspring_from_egg(&self, sim: &mut Sim, i: usize, _player: usize, baby: usize) {
                let at = sim.entities[baby].block_pos();
                let special = sim.special_multiplier(at);
                // RANDOM: `this.random.nextFloat() < 0.55F * difficultyModifier`.
                let can = sim.entities[i].random.next_float() < 0.55 * special;
                sim.mob_mut(baby).can_pick_up_loot = can;
            }

            fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
                if $v == Variant::ZombieVillager {
                    let e = ext(sim, i);
                    !e.villager_converting && e.villager_xp == 0
                } else {
                    true
                }
            }

            fn baby_dims(&self) -> Option<(f32, f32, f32)> {
                Some((0.49, 0.98, $baby_eye))
            }

            fn set_baby(&self, sim: &mut Sim, i: usize, baby: bool) {
                sim.zombie_set_baby(i, baby);
            }

            fn can_break_doors(&self, sim: &Sim, i: usize) -> bool {
                can_break_doors(sim, i)
            }

            fn set_can_break_doors(&self, sim: &mut Sim, i: usize, can: bool) {
                sim.zombie_set_can_break_doors(i, can);
            }

            fn can_hold_item(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
                // `Zombie.canHoldItem`: a baby riding something keeps off eggs.
                !(item_in_tag(sim, stack, "minecraft:eggs")
                    && sim.living(i).is_baby()
                    && sim.entities[i].vehicle.is_some())
            }

            fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
                match $v {
                    Variant::ZombifiedPiglin => self.can_hold_item(sim, i, stack),
                    Variant::Drowned => {
                        !item_in_tag(sim, stack, "minecraft:spears")
                            && stack.item != "minecraft:glow_ink_sac"
                            && self.can_hold_item(sim, i, stack)
                    }
                    _ => stack.item != "minecraft:glow_ink_sac" && self.can_hold_item(sim, i, stack),
                }
            }

            fn can_replace_current_item(&self, sim: &Sim, i: usize, new: &Stack, current: &Stack, slot: Slot) -> bool {
                if $v == Variant::Drowned && current.item == "minecraft:nautilus_shell" {
                    return false;
                }
                sim.mob_can_replace_current_item(i, new, current, slot)
            }

            fn preferred_weapon_tag(&self, _sim: &Sim, _i: usize) -> Option<&'static str> {
                match $v {
                    Variant::Drowned => Some("minecraft:drowned_preferred_weapons"),
                    Variant::Frostbite => Some("minecraft:frostbite_preferred_weapons"),
                    _ => None,
                }
            }

            fn pushed_by_fluid(&self, sim: &Sim, i: usize) -> bool {
                !self.is_swimming(sim, i)
            }

            fn is_swimming(&self, sim: &Sim, i: usize) -> bool {
                $v == Variant::Drowned && ext(sim, i).swimming
            }

            fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
                if $v == Variant::Drowned && drowned_under_water(sim, i) && drowned_wants_to_swim(sim, i) {
                    sim.move_relative(i, 0.01, input);
                    let v = sim.entities[i].vel;
                    sim.entity_move(i, v);
                    let v = &mut sim.entities[i].vel;
                    v[0] *= 0.9;
                    v[1] *= 0.9;
                    v[2] *= 0.9;
                    return true;
                }
                false
            }

            fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
                drowned_move_tick(sim, i);
            }

            fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, _power: f32) {
                if $v == Variant::Frostbite {
                    frostbite_throw_ice_ball(sim, i, target);
                } else {
                    drowned_throw_trident(sim, i, target);
                }
            }
        }
    };
}

zombie_kind!(Zombie, Variant::Zombie, 0.775);
zombie_kind!(Husk, Variant::Husk, 0.825);
zombie_kind!(Drowned, Variant::Drowned, 0.775);
zombie_kind!(Frostbite, Variant::Frostbite, 0.775);
zombie_kind!(ZombieVillager, Variant::ZombieVillager, 0.67);
zombie_kind!(ZombifiedPiglin, Variant::ZombifiedPiglin, 0.78);

impl MobKind for Giant {
    /// `Giant.getWalkTargetValue`: the darker the better.
    fn walk_target_value(&self, sim: &Sim, _i: usize, pos: Pos) -> f32 {
        sim.pathfinding_cost_from_light(pos)
    }
}

/// `ZombieVillager.tick` before `Zombie`'s: the cure counts down.
fn zombie_villager_tick(sim: &mut Sim, i: usize) {
    if sim.is_alive(i) && ext(sim, i).villager_converting {
        let amount = sim.zombie_villager_conversion_progress(i);
        let e = ext_mut(sim, i);
        e.villager_conversion_time -= amount;
        if e.villager_conversion_time <= 0 {
            sim.zombie_villager_finish_conversion(i);
        }
    }
}

/// `ZombifiedPiglin.customServerAiStep`.
fn zombified_piglin_server_ai_step(sim: &mut Sim, i: usize) {
    let has = sim.living(i).attributes.modifier("minecraft:movement_speed", "minecraft:attacking").is_some();
    if sim.neutral_is_angry(i) {
        if !sim.living(i).is_baby() && !has {
            sim.living_mut(i).attributes.add_modifier(
                "minecraft:movement_speed",
                Modifier { id: "minecraft:attacking".into(), amount: 0.05, op: Operation::AddValue },
            );
        }
        // `maybePlayFirstAngerSound`.
        let e = ext_mut(sim, i);
        if e.play_first_anger_sound_in > 0 {
            e.play_first_anger_sound_in -= 1;
            if e.play_first_anger_sound_in == 0 {
                // `playAngerSound`: the pitch is `getVoicePitch() * 1.8F`.
                sim.voice_pitch(i);
            }
        }
    } else if has {
        sim.living_mut(i).attributes.remove_modifier("minecraft:movement_speed", "minecraft:attacking");
    }
    sim.neutral_update_persistent_anger(i, true);
    if sim.mob_target(i).is_some() {
        // `maybeAlertOthers`.
        if ext(sim, i).ticks_until_next_alert > 0 {
            ext_mut(sim, i).ticks_until_next_alert -= 1;
        } else {
            let t = sim.mob_target(i).expect("a target");
            if sim.mob_has_line_of_sight(i, t) {
                sim.zombified_piglin_alert_others(i);
            }
            // RANDOM: `ALERT_INTERVAL.sample(this.random)`: 80 to 120.
            let n = sim.entities[i].random.next_int_between(80, 120);
            ext_mut(sim, i).ticks_until_next_alert = n;
        }
    }
}

/// `isUnderWater` of a drowned: its eyes are in water.
fn drowned_under_water(sim: &Sim, i: usize) -> bool {
    sim.entities[i].eye_in_water
}

/// `Drowned.wantsToSwim`.
fn drowned_wants_to_swim(sim: &Sim, i: usize) -> bool {
    ext(sim, i).searching_for_land || sim.mob_target(i).is_some_and(|t| sim.is_in_water(t))
}

/// `Drowned.closeToNextPos`: within 2 of where its path ends.
fn drowned_close_to_next_pos(sim: &Sim, i: usize) -> bool {
    let Some(target) = sim.mob(i).nav.as_ref().and_then(|n| n.path()).map(|p| p.target()) else { return false };
    let p = sim.entities[i].pos;
    let d = (p[0] - target.x as f64).powi(2) + (p[1] - target.y as f64).powi(2) + (p[2] - target.z as f64).powi(2);
    d < 4.0
}

/// `DrownedMoveControl.tick`.
fn drowned_move_tick(sim: &mut Sim, i: usize) {
    let target = sim.mob_target(i);
    if drowned_wants_to_swim(sim, i) && sim.is_in_water(i) {
        let ty = target.map(|t| sim.entities[t].pos[1]);
        if ty.is_some_and(|y| y > sim.entities[i].pos[1]) || ext(sim, i).searching_for_land {
            sim.entities[i].vel[1] += 0.002;
        }
        let mc = sim.mob(i).move_control.clone();
        if mc.operation != MoveOp::MoveTo || sim.mob_nav_done(i) {
            sim.mob_set_speed(i, 0.0);
            return;
        }
        let p = sim.entities[i].pos;
        let xd = mc.wanted[0] - p[0];
        let mut yd = mc.wanted[1] - p[1];
        let zd = mc.wanted[2] - p[2];
        let dd = (xd * xd + yd * yd + zd * zd).sqrt();
        yd /= dd;
        let y_rot_d = yaw_toward(xd, zd);
        let l = sim.living_mut(i);
        l.y_rot = rotlerp(l.y_rot, y_rot_d, 90.0);
        l.y_body_rot = l.y_rot;
        let target_speed = (mc.speed_modifier * sim.living(i).attributes.value("minecraft:movement_speed")) as f32;
        let speed = sim.living(i).speed;
        let new_speed = speed + 0.125 * (target_speed - speed);
        sim.mob_set_speed(i, new_speed);
        let s = new_speed as f64;
        let v = &mut sim.entities[i].vel;
        v[0] += s * xd * 0.005;
        v[1] += s * yd * 0.1;
        v[2] += s * zd * 0.005;
    } else {
        if !sim.entities[i].on_ground {
            sim.entities[i].vel[1] -= 0.008;
        }
        sim.default_move_tick(i);
    }
}

/// `Drowned.performRangedAttack`: a trident like the one in hand thrown at the target's lower
/// third, then the throw sound's pitch.
fn drowned_throw_trident(sim: &mut Sim, i: usize, target: usize) {
    let held = sim.living(i).item(Slot::MainHand).filter(|s| s.item == "minecraft:trident").cloned();
    let stack = held.unwrap_or_else(|| sim.stack_of("minecraft:trident"));
    let p = sim.entities[i].pos;
    let at = [p[0], sim.eye_y(i) - 0.1f32 as f64, p[2]];
    let k = sim.new_trident(i, stack.clone());
    let tp = sim.entities[target].pos;
    let th = sim.entities[target].size().1 as f64;
    let xd = tp[0] - p[0];
    let yd = tp[1] + th * 0.3333333333333333 - at[1];
    let zd = tp[2] - p[2];
    let dist = (xd * xd + zd * zd).sqrt();
    let uncertainty = (14 - sim.difficulty_id() * 4) as f32;
    // `getTrajectoryCorrectionFactor`: four times the trident's gravity.
    sim.shoot(k, [xd, yd + dist * (0.05 * 4.0), zd], 1.6, uncertainty);
    sim.projectile_spawned(k, &stack);
    // RANDOM: `1.0F / (this.getRandom().nextFloat() * 0.4F + 0.8F)`, the throw sound's pitch.
    sim.entities[i].random.next_float();
}

/// `RangedZombie.performRangedAttack` of a frostbite: an ice ball thrown at the target's lower
/// third, then the throw sound's pitch.
fn frostbite_throw_ice_ball(sim: &mut Sim, i: usize, target: usize) {
    let held = sim.living(i).item(Slot::MainHand).filter(|s| s.item == "minecraft:ice_ball").cloned();
    let stack = held.unwrap_or_else(|| sim.stack_of("minecraft:ice_ball"));
    let k = sim.new_thrown(i, Throwable::IceBall, stack.clone());
    let (p, tp) = (sim.entities[i].pos, sim.entities[target].pos);
    let xd = tp[0] - p[0];
    let yd = tp[1] + sim.entities[target].size().1 as f64 * 0.3333333333333333 - sim.entities[k].pos[1];
    let zd = tp[2] - p[2];
    let dist = (xd * xd + zd * zd).sqrt();
    let uncertainty = (14 - sim.difficulty_id() * 4) as f32;
    // `getTrajectoryCorrectionFactor`: four times the ice ball's gravity.
    sim.shoot(k, [xd, yd + dist * (0.03 * 4.0), zd], 1.6, uncertainty);
    sim.projectile_spawned(k, &stack);
    // RANDOM: `0.4F / (this.getRandom().nextFloat() * 0.4F + 0.8F)`, the throw sound's pitch.
    sim.entities[i].random.next_float();
}

/// `RangedZombie.shouldDoRangedAttack` of a frostbite: with an ice ball in hand and its target
/// within 16 blocks, it throws from 5 blocks off, goes on until 3, and closer by only when it can
/// neither reach nor walk to its target.
fn frostbite_should_throw(sim: &mut Sim, i: usize) -> bool {
    if sim.living(i).item(Slot::MainHand).is_none_or(|s| s.item != "minecraft:ice_ball") {
        return false;
    }
    let Some(t) = sim.mob_target(i).filter(|&t| sim.is_alive(t)) else { return false };
    let d = sim.dist_sqr_between(i, t);
    if d > 256.0 {
        return false;
    }
    if d >= if ext(sim, i).ranged { 9.0 } else { 25.0 } {
        return true;
    }
    if sim.mob_within_melee_range(i, t) {
        return false;
    }
    let at = sim.entities[t].block_pos();
    let path = sim.with_nav(i, |sim, nav, pm, r| match nav.path() {
        Some(p) => Some(p.clone()),
        None => nav.create_path_to_entity(sim, pm, r, at, 0),
    });
    path.is_some_and(|p| p.target() == at && !p.can_reach())
}

/// `RangedZombie.RangedZombieRangedAttackGoal` of a frostbite: a [`RangedAttackGoal`] that walks
/// on while in range, with intervals by the difficulty.
#[derive(Clone, Debug)]
pub struct FrostbiteRangedAttackGoal {
    pub base: RangedAttackGoal,
}

impl FrostbiteRangedAttackGoal {
    fn new() -> FrostbiteRangedAttackGoal {
        let mut base = RangedAttackGoal::with(1.0, 20, 40, 16.0);
        base.stop_when_in_range = false;
        FrostbiteRangedAttackGoal { base }
    }
}

impl Goal for FrostbiteRangedAttackGoal {
    goal_basics!("RangedZombieRangedAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && frostbite_should_throw(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `super.canContinueToUse()` asks this goal's own `canUse`.
        (self.can_use(sim, me) || self.base.still_going_to_target(sim, me)) && frostbite_should_throw(sim, me)
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.mob_mut(me).aggressive = true;
        ext_mut(sim, me).ranged = true;
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
        sim.mob_mut(me).aggressive = false;
        ext_mut(sim, me).ranged = false;
    }
    fn requires_update_every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        // `getRangedAttackIntervalMin` and `getRangedAttackIntervalMax`.
        (self.base.attack_interval_min, self.base.attack_interval_max) = match sim.difficulty_id() {
            1 => (60, 60),
            3 => (15, 30),
            _ => (20, 40),
        };
        self.base.tick(sim, me);
    }
}

/// `DrownedGoToBeachGoal.isValidTarget`: two empty blocks above one it can stand on, by the
/// block's collision shape for this drowned (`BlockState.entityCanStandOn`): powder snow bears
/// one in leather boots that is above it.
fn drowned_beach_valid(sim: &Sim, me: usize, pos: Pos) -> bool {
    let above = pos.above();
    let boxes = sim.collision_boxes(sim.get(pos), pos, &sim.coll_ctx(me));
    sim.p.is_air(sim.get(above))
        && sim.p.is_air(sim.get(above.above()))
        && crate::push::boxes_support(&boxes, rdk_core::Dir::Up, rdk_core::data::Support::Full)
}

/// `Zombie.ZombieAttackTurtleEggGoal`: a [`RemoveBlockGoal`] for turtle eggs that stomps from a
/// little further (1.14) with the zombie's sounds.
#[derive(Clone, Debug)]
pub struct ZombieAttackTurtleEggGoal(pub RemoveBlockGoal);

impl Goal for ZombieAttackTurtleEggGoal {
    goal_basics!("ZombieAttackTurtleEggGoal");

    fn flags(&self) -> Flags {
        self.0.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_use(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_continue_to_use(sim, me)
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.0.start(sim, me)
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.0.stop(sim, me)
    }
    fn requires_update_every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.0.tick(sim, me)
    }
}

/// `SpearUseGoal`: with a spear and a target, it closes in, holds the spear down for the
/// weapon's time, then backs off and charges again.
#[derive(Clone, Debug)]
pub struct SpearUseGoal {
    state: Option<SpearUseState>,
    pub speed_modifier_when_charging: f64,
    pub speed_modifier_when_repositioning: f64,
    pub approach_distance_sq: f32,
    pub target_in_range_radius_sq: f32,
}

#[derive(Clone, Debug)]
struct SpearUseState {
    engage_time: i32,
    fleeing_time: i32,
    away_pos: Option<[f64; 3]>,
    done: bool,
}

impl SpearUseState {
    fn tick_and_check_engagement(&mut self) -> bool {
        if self.engage_time > 0 {
            self.engage_time -= 1;
            if self.engage_time == 0 {
                return true;
            }
        }
        false
    }

    fn tick_and_check_fleeing(&mut self) -> bool {
        if self.fleeing_time > 0 {
            self.fleeing_time += 1;
            // `MAX_FLEEING_TIME`: `reducedTickDelay(100)`.
            if self.fleeing_time as f64 > reduced_tick_delay(100) as f64 {
                self.done = true;
                return true;
            }
        }
        false
    }
}

impl SpearUseGoal {
    /// `new SpearUseGoal(mob, speedWhenCharging, speedWhenRepositioning, approachDistance,
    /// targetInRangeRadius)`.
    pub fn new(charging: f64, repositioning: f64, approach: f32, in_range: f32) -> SpearUseGoal {
        SpearUseGoal {
            state: None,
            speed_modifier_when_charging: charging,
            speed_modifier_when_repositioning: repositioning,
            approach_distance_sq: approach * approach,
            target_in_range_radius_sq: in_range * in_range,
        }
    }

    fn able_to_attack(sim: &Sim, me: usize) -> bool {
        sim.mob_target(me).is_some()
            && sim.living(me).item(Slot::MainHand).is_some_and(|s| crate::mob::brain::behaviors::spear::kinetic_weapon_use_duration(&s.item).is_some())
    }

    fn away(sim: &mut Sim, me: usize, min: f64, max: f64, from: [f64; 3]) -> Option<[f64; 3]> {
        sim.spear_pos_away(me, min, max, from)
    }
}

impl Goal for SpearUseGoal {
    goal_basics!("SpearUseGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        SpearUseGoal::able_to_attack(sim, me) && !sim.mob_is_using_item(me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.state.as_ref().is_some_and(|s| !s.done) && SpearUseGoal::able_to_attack(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_mut(me).aggressive = true;
        self.state = Some(SpearUseState { engage_time: -1, fleeing_time: -1, away_pos: None, done: false });
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
        sim.mob_mut(me).aggressive = false;
        self.state = None;
        sim.mob_stop_using_item(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(mut state) = self.state.take() else { return };
        let Some(target) = sim.mob_target(me) else {
            self.state = Some(state);
            return;
        };
        let tp = sim.entities[target].pos;
        let p = sim.entities[me].pos;
        let dist_sqr = (p[0] - tp[0]).powi(2) + (p[1] - tp[1]).powi(2) + (p[2] - tp[2]).powi(2);
        // `chargeSpeedModifier` of the mob it rides, if any.
        let speed = sim.root_vehicle_charge_speed(me) as f64;
        let mount = if sim.entities[me].vehicle.is_some() { 2.0 } else { 0.0 };
        sim.mob_turn_to(me, target, 30.0, 30.0);
        sim.mob_look_at_entity_with(me, target, 30.0, 30.0);
        if state.engage_time < 0 {
            if dist_sqr > self.approach_distance_sq as f64 {
                sim.mob_move_to_entity(me, target, speed * self.speed_modifier_when_repositioning);
                self.state = Some(state);
                return;
            }
            let item = sim.living(me).item(Slot::MainHand).map(|s| s.item.clone()).unwrap_or_default();
            state.engage_time = reduced_tick_delay(crate::mob::brain::behaviors::spear::kinetic_weapon_use_duration(&item).unwrap_or(0));
            sim.mob_start_using_item(me, Slot::MainHand);
        }
        if state.tick_and_check_engagement() {
            sim.mob_stop_using_item(me);
            let d = dist_sqr.sqrt();
            state.away_pos = SpearUseGoal::away(sim, me, (9.0 + mount - d).max(0.0), (11.0 + mount - d).max(1.0), tp);
            state.fleeing_time = 1;
        }
        if !state.tick_and_check_fleeing() {
            if let Some(a) = state.away_pos {
                sim.mob_move_to(me, a, speed * self.speed_modifier_when_repositioning);
                if sim.mob_nav_done(me) {
                    if state.fleeing_time > 0 {
                        state.done = true;
                        self.state = Some(state);
                        return;
                    }
                    state.away_pos = None;
                }
            } else {
                sim.mob_move_to_entity(me, target, speed * self.speed_modifier_when_charging);
                if dist_sqr < self.target_in_range_radius_sq as f64 || sim.mob_nav_done(me) {
                    let d = dist_sqr.sqrt();
                    state.away_pos = SpearUseGoal::away(sim, me, 6.0 + mount - d, 7.0 + mount - d, tp);
                }
            }
        }
        self.state = Some(state);
    }
}

/// `Drowned.DrownedGoToWaterGoal`: by day, out of water, to a water block nearby.
#[derive(Clone, Debug)]
pub struct DrownedGoToWaterGoal {
    wanted: [f64; 3],
    pub speed_modifier: f64,
}

impl Goal for DrownedGoToWaterGoal {
    goal_basics!("DrownedGoToWaterGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !bright_outside(sim) || sim.is_in_water(me) {
            return false;
        }
        // `getWaterPos`.
        let pos = sim.entities[me].block_pos();
        for _ in 0..10 {
            let r = &mut sim.entities[me].random;
            // RANDOM: `random.nextInt(20) - 10`, `2 - random.nextInt(8)`, `random.nextInt(20) - 10`.
            let x = r.next_int(20) - 10;
            let y = 2 - r.next_int(8);
            let z = r.next_int(20) - 10;
            let p = Pos::new(pos.x + x, pos.y + y, pos.z + z);
            if sim.id_is(sim.get(p), "minecraft:water") {
                self.wanted = [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
                return true;
            }
        }
        false
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.wanted, self.speed_modifier);
    }
}

/// `Drowned.DrownedTridentAttackGoal`: a [`RangedAttackGoal`] for a drowned with a trident in
/// hand, which raises it meanwhile.
#[derive(Clone, Debug)]
pub struct DrownedTridentAttackGoal {
    pub base: RangedAttackGoal,
}

impl Goal for DrownedTridentAttackGoal {
    goal_basics!("DrownedTridentAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && sim.living(me).item(Slot::MainHand).is_some_and(|s| s.item == "minecraft:trident")
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.mob_mut(me).aggressive = true;
        sim.mob_start_using_item(me, Slot::MainHand);
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
        sim.mob_stop_using_item(me);
        sim.mob_mut(me).aggressive = false;
    }
    fn requires_update_every_tick(&self) -> bool {
        self.base.requires_update_every_tick()
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me)
    }
}

/// `Drowned.DrownedAttackGoal`: the zombie attack, at targets it is fine with.
#[derive(Clone, Debug)]
pub struct DrownedAttackGoal {
    pub base: ZombieAttackGoal,
}

impl Goal for DrownedAttackGoal {
    goal_basics!("DrownedAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && drowned_ok_target(sim, sim.mob_target(me))
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me) && drowned_ok_target(sim, sim.mob_target(me))
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me)
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me)
    }
    fn requires_update_every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me)
    }
}

/// `Drowned.DrownedGoToBeachGoal`: at night, in water near the surface, to land.
#[derive(Clone, Debug)]
pub struct DrownedGoToBeachGoal {
    pub base: MoveToBlock,
}

impl Goal for DrownedGoToBeachGoal {
    goal_basics!("DrownedGoToBeachGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me, |s, p| drowned_beach_valid(s, me, p), MoveToBlock::default_next_start_tick)
            && !bright_outside(sim)
            && sim.is_in_water(me)
            && sim.entities[me].pos[1] >= (sim.dimension_type().sea_level - 3) as f64
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, &|s, p| drowned_beach_valid(s, me, p))
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).searching_for_land = false;
        self.base.start(sim, me);
    }
    fn requires_update_every_tick(&self) -> bool {
        true
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me)
    }
}

/// `Drowned.DrownedSwimUpGoal`: at night, deep in water, up toward the surface.
#[derive(Clone, Debug)]
pub struct DrownedSwimUpGoal {
    pub speed_modifier: f64,
    pub sea_level: i32,
    stuck: bool,
}

impl DrownedSwimUpGoal {
    fn usable(&self, sim: &Sim, me: usize) -> bool {
        !bright_outside(sim) && sim.is_in_water(me) && sim.entities[me].pos[1] < (self.sea_level - 2) as f64
    }
}

impl Goal for DrownedSwimUpGoal {
    goal_basics!("DrownedSwimUpGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.usable(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.usable(sim, me) && !self.stuck
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let p = sim.entities[me].pos;
        if p[1] < (self.sea_level - 1) as f64 && (sim.mob_nav_done(me) || drowned_close_to_next_pos(sim, me)) {
            let towards = [p[0], (self.sea_level - 1) as f64, p[2]];
            let Some(next) = sim.mob_default_random_pos_towards(me, 4, 8, towards, std::f32::consts::FRAC_PI_2 as f64) else {
                self.stuck = true;
                return;
            };
            sim.mob_move_to(me, next, self.speed_modifier);
        }
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).searching_for_land = true;
        self.stuck = false;
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).searching_for_land = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ZombieAttackTurtleEggGoal`: a silent zombie draws no pitch for the sounds of an egg.
    #[test]
    fn a_silent_zombie_draws_nothing_for_an_egg() {
        let mut sim = super::super::test_sim();
        let uid = sim.summon_mob("minecraft:zombie", [0.5, 1.0, 0.5], &Default::default()).unwrap();
        let i = sim.index_of(uid).unwrap();
        for silent in [false, true] {
            sim.living_mut(i).silent = silent;
            let (mut own, mut level) = (sim.entities[i].random.clone(), sim.random.clone());
            if !silent {
                own.next_float();
                level.next_float();
            }
            destroy_egg_sound(&mut sim, i, Pos::new(0, 1, 0));
            break_egg_sound(&mut sim, i, Pos::new(0, 1, 0));
            assert_eq!(sim.entities[i].random.clone().next_long(), own.next_long(), "{silent}");
            assert_eq!(sim.random.clone().next_long(), level.next_long(), "{silent}");
        }
    }

    /// `Drowned.updateSwimming` asks for its eyes under water after the fluid update of the same
    /// `baseTick`, so it swims from its first tick on.
    #[test]
    fn a_drowned_swims_in_its_first_tick_under_water() {
        for (depth, swims) in [(3, true), (1, false)] {
            let mut sim = super::super::test_sim();
            let water = sim.p.data.id_of(&rdk_core::BlockState::parse("water[level=0]").unwrap()).unwrap();
            for y in 1..=depth {
                sim.put(Pos::new(0, y, 0), water);
            }
            let uid = sim.summon_mob("minecraft:drowned", [0.5, 1.0, 0.5], &Default::default()).unwrap();
            let i = sim.index_of(uid).unwrap();
            ext_mut(&mut sim, i).searching_for_land = true;
            sim.tick();
            let i = sim.index_of(uid).unwrap();
            assert_eq!(ext(&sim, i).swimming, swims, "{depth}");
        }
    }
}
