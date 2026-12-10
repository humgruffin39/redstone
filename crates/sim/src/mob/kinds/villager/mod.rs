//! Villagers (`Villager`, `AbstractVillager`, `VillagerGoalPackages`): their data (type,
//! profession, level), brain, inventory, food, gossip, trades and golem calls.
//!
//! The simulator has no players trading, no raids and no biomes: a villager never has a
//! trading player, `getRaidAt` is always null, and every villager is of the plains type (with a
//! note where the game would ask the biome). Lightning turning a villager into a witch and a
//! zombie turning it into a zombie villager are not copied.

mod behaviors;
mod gossip;
mod profession;
mod trade_data;
mod trades;

pub use behaviors::*;
pub use gossip::{GossipContainer, GossipType};
pub use profession::{Profession, VillagerData, VillagerType};
pub use trades::{MerchantOffer, TradeDef, TradeSetDef, trade, trade_set};

use super::super::brain::behaviors::misc::{
    LookFilter, MobCategory, go_to_wanted_item, interact_with, interact_with_type, set_entity_look_target,
    set_look_and_interact, set_walk_target_away_from, trigger_one_shuffled,
};
use super::super::brain::behaviors::poi::{
    acquire_poi, go_to_closest_village, inside_brownian_walk, interact_with_door, locate_hiding_place,
    set_closest_home_as_walk_target, set_hidden_state, sleep_in_bed, stroll_around_poi, stroll_to_poi,
    stroll_to_poi_list, update_activity_from_schedule, validate_nearby_poi, village_bound_random_stroll, wake_up,
};
use super::super::brain::behaviors::{
    look_at_target_sink, move_to_target_sink, move_to_target_sink_timed, set_walk_target_from_look_target, swim,
};
use super::super::brain::sensors::{
    GolemSensor, NearestBedSensor, NearestItemSensor, PlayerSensor, SecondaryPoiSensor, VillagerBabiesSensor,
    villager_hostiles_sensor,
};
use super::super::brain::{
    Activity, Behavior, BehaviorControl, Brain, DoNothing, GateBehavior, HurtBySensor, Memory, MemoryStatus,
    MemoryValue, NearestLivingEntitySensor, OneShot, OrderPolicy, RunningPolicy, Schedule, priorities, run_one,
};
use super::super::{MobExt, MobKind, MobOptions, SpawnReason};
use crate::Sim;
use crate::entity::{EntityKind, intersects};
use crate::living::DamageSource;
use crate::poi::PoiType;
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::data::flags;
use std::any::Any;

/// An activity's behaviors by priority.
type Package = Vec<(i32, Box<dyn BehaviorControl>)>;

/// An activity's memory requirements.
type Conditions = Vec<(Memory, MemoryStatus)>;

/// `Villager.SPEED_MODIFIER` as the packages get it.
const SPEED: f32 = 0.5;

/// The `VILLAGER_FOOD` component's nutrition, hard-coded from `Items` (26.3): bread 4, carrot,
/// potato and beetroot 1.
pub fn villager_food(id: &str) -> Option<i32> {
    match id {
        "minecraft:bread" => Some(4),
        "minecraft:carrot" | "minecraft:potato" | "minecraft:beetroot" => Some(1),
        _ => None,
    }
}

/// The `minecraft:villager` type.
#[derive(Debug)]
pub struct Villager;

/// What a `Villager` keeps beyond `Mob`.
#[derive(Clone, Debug)]
pub struct VillagerExt {
    pub data: VillagerData,
    /// `DATA_VILLAGER_DATA_FINALIZED`.
    pub finalized: bool,
    pub food_level: i32,
    pub gossips: GossipContainer,
    pub last_gossip_time: i64,
    pub last_gossip_decay_time: i64,
    /// `villagerXp`.
    pub xp: i32,
    pub last_restock_game_time: i64,
    pub restocks_today: i32,
    pub last_restock_check_day: i64,
    /// `inventory`, a `SimpleContainer(8)`.
    pub inventory: [Option<Stack>; 8],
    /// `offers`: `None` until first asked for.
    pub offers: Option<Vec<MerchantOffer>>,
    pub unhappy_counter: i32,
}

impl Default for VillagerExt {
    fn default() -> VillagerExt {
        VillagerExt {
            data: VillagerData::default(),
            finalized: false,
            food_level: 0,
            gossips: GossipContainer::default(),
            last_gossip_time: 0,
            last_gossip_decay_time: 0,
            xp: 0,
            last_restock_game_time: 0,
            restocks_today: 0,
            last_restock_check_day: 0,
            inventory: std::array::from_fn(|_| None),
            offers: None,
            unhappy_counter: 0,
        }
    }
}

impl MobExt for VillagerExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn can_breed(sim: &mut Sim, i: usize) -> bool {
    sim.villager_can_breed(i)
}

/// `getFullLookBehavior`.
fn full_look(sim: &mut Sim) -> (i32, Box<dyn BehaviorControl>) {
    let mut list: Vec<(Box<dyn BehaviorControl>, i32)> = vec![
        (set_entity_look_target(LookFilter::Type("minecraft:cat"), 8.0), 8),
        (set_entity_look_target(LookFilter::Type("minecraft:villager"), 8.0), 2),
        (set_entity_look_target(LookFilter::Type("minecraft:player"), 8.0), 2),
    ];
    for c in [
        MobCategory::Creature,
        MobCategory::WaterCreature,
        MobCategory::Axolotls,
        MobCategory::UndergroundWaterCreature,
        MobCategory::WaterAmbient,
        MobCategory::Monster,
    ] {
        list.push((set_entity_look_target(LookFilter::Category(c), 8.0), 1));
    }
    list.push((DoNothing::boxed(30, 60), 2));
    (5, run_one(sim, Vec::new(), list).boxed())
}

/// `getMinimalLookBehavior`.
fn minimal_look(sim: &mut Sim) -> (i32, Box<dyn BehaviorControl>) {
    let list: Vec<(Box<dyn BehaviorControl>, i32)> = vec![
        (set_entity_look_target(LookFilter::Type("minecraft:villager"), 8.0), 2),
        (set_entity_look_target(LookFilter::Type("minecraft:player"), 8.0), 2),
        (DoNothing::boxed(30, 60), 8),
    ];
    (5, run_one(sim, Vec::new(), list).boxed())
}

/// A gate that runs one of `TradeWithVillager` or `VillagerMakeLove`, erasing `erase` after.
fn ordered_gate(sim: &mut Sim, erase: Memory, b: Box<dyn BehaviorControl>) -> Box<dyn BehaviorControl> {
    GateBehavior::new(sim, Vec::new(), vec![erase], OrderPolicy::Ordered, RunningPolicy::RunOne, vec![(b, 1)]).boxed()
}

fn held_job_site(sim: &Sim, i: usize, t: PoiType) -> bool {
    sim.villager_profession(i).held_job_site(t)
}

fn acquirable_job_site(sim: &Sim, i: usize, t: PoiType) -> bool {
    sim.villager_profession(i).acquirable_job_site(t)
}

/// `validateBedPoi`: a free bed villagers can sleep on.
fn validate_bed_poi(sim: &Sim, pos: Pos) -> bool {
    let s = sim.get(pos);
    sim.p.info(s).has_tag("minecraft:villagers_can_sleep_on_bed") && sim.p.data.get(s, "occupied") != Some("true")
}

/// `VillagerGoalPackages.getCorePackage(profession, speedModifier)`.
fn core_package(profession: Profession) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let mut out = priorities(
        0,
        vec![swim(0.8), interact_with_door(), look_at_target_sink(45, 90), villager_panic_trigger(), wake_up()],
    );
    out.extend([
        (0, OneShot::boxed(ReactToBell)),
        (0, OneShot::boxed(SetRaidStatus)),
        (0, validate_nearby_poi(held_job_site, Memory::JobSite)),
        (0, validate_nearby_poi(acquirable_job_site, Memory::PotentialJobSite)),
        (1, move_to_target_sink(None)),
        (2, OneShot::boxed(PoiCompetitorScan)),
        (3, look_and_follow_trading_player_sink(SPEED)),
        (5, go_to_wanted_item(|_, _| true, SPEED, false, 4)),
    ]);
    let acquirable: fn(PoiType) -> bool = match profession {
        Profession::None => |t| t.is_acquirable_job_site(),
        p => match p.job_site() {
            Some(PoiType::Armorer) => |t| t == PoiType::Armorer,
            Some(PoiType::Butcher) => |t| t == PoiType::Butcher,
            Some(PoiType::Cartographer) => |t| t == PoiType::Cartographer,
            Some(PoiType::Cleric) => |t| t == PoiType::Cleric,
            Some(PoiType::Farmer) => |t| t == PoiType::Farmer,
            Some(PoiType::Fisherman) => |t| t == PoiType::Fisherman,
            Some(PoiType::Fletcher) => |t| t == PoiType::Fletcher,
            Some(PoiType::Leatherworker) => |t| t == PoiType::Leatherworker,
            Some(PoiType::Librarian) => |t| t == PoiType::Librarian,
            Some(PoiType::Mason) => |t| t == PoiType::Mason,
            Some(PoiType::Shepherd) => |t| t == PoiType::Shepherd,
            Some(PoiType::Toolsmith) => |t| t == PoiType::Toolsmith,
            Some(PoiType::Weaponsmith) => |t| t == PoiType::Weaponsmith,
            _ => |_| false,
        },
    };
    out.extend([
        (6, acquire_poi(acquirable, Memory::JobSite, Memory::PotentialJobSite, true, None, |_, _| true)),
        (7, go_to_potential_job_site(SPEED)),
        (8, OneShot::boxed(YieldJobSite { speed: SPEED })),
        (10, acquire_poi(|t| t == PoiType::Home, Memory::Home, Memory::Home, false, Some(14), validate_bed_poi)),
        (10, acquire_poi(|t| t == PoiType::Meeting, Memory::MeetingPoint, Memory::MeetingPoint, true, Some(14), |_, _| true)),
        (10, OneShot::boxed(AssignProfessionFromJobSite)),
        (10, OneShot::boxed(ResetProfession)),
    ]);
    out
}

/// `getWorkPackage(profession, speedModifier)`.
fn work_package(sim: &mut Sim, profession: Profession) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let farmer = profession == Profession::Farmer;
    let work = run_one(
        sim,
        Vec::new(),
        vec![
            (work_at_poi(farmer), 7),
            (stroll_around_poi(Memory::JobSite, 0.4, 4), 2),
            (stroll_to_poi(Memory::JobSite, 0.4, 1, 10), 5),
            (stroll_to_poi_list(Memory::SecondaryJobSite, SPEED, 1, 6, Memory::JobSite), 5),
            (harvest_farmland(), if farmer { 2 } else { 5 }),
            (use_bonemeal(), if farmer { 4 } else { 7 }),
        ],
    );
    vec![
        minimal_look(sim),
        (5, work.boxed()),
        (10, show_trades_to_player(400, 1600)),
        (10, set_look_and_interact("minecraft:player", 4)),
        (2, set_walk_target_from_block_memory(Memory::JobSite, SPEED, 9, 100, 1200)),
        (3, give_gift_to_hero(100)),
        (99, update_activity_from_schedule()),
    ]
}

/// `getPlayPackage(speedModifier)`.
fn play_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let look = full_look(sim);
    let play = run_one(
        sim,
        vec![(Memory::VisibleVillagerBabies, MemoryStatus::ValueAbsent)],
        vec![
            (interact_with_type("minecraft:villager", 8, Memory::InteractionTarget, SPEED, 2), 2),
            (interact_with_type("minecraft:cat", 8, Memory::InteractionTarget, SPEED, 2), 1),
            (village_bound_random_stroll(SPEED, 10, 7), 1),
            (set_walk_target_from_look_target(SPEED, 2), 1),
            (jump_on_bed(SPEED), 2),
            (DoNothing::boxed(20, 40), 2),
        ],
    );
    vec![
        (0, move_to_target_sink_timed(80, 120, None)),
        look,
        (5, OneShot::boxed(PlayTagWithOtherKids)),
        (5, play.boxed()),
        (99, update_activity_from_schedule()),
    ]
}

/// `getRestPackage(speedModifier)`.
fn rest_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let wander = run_one(
        sim,
        vec![(Memory::Home, MemoryStatus::ValueAbsent)],
        vec![
            (set_closest_home_as_walk_target(SPEED), 1),
            (inside_brownian_walk(SPEED), 4),
            (go_to_closest_village(SPEED, 4), 2),
            (DoNothing::boxed(20, 40), 2),
        ],
    );
    vec![
        (2, set_walk_target_from_block_memory(Memory::Home, SPEED, 1, 150, 1200)),
        (3, validate_nearby_poi(|_, _, t| t == PoiType::Home, Memory::Home)),
        (3, sleep_in_bed()),
        (5, wander.boxed()),
        minimal_look(sim),
        (99, update_activity_from_schedule()),
    ]
}

/// `getMeetPackage(speedModifier)`.
fn meet_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let gate = trigger_one_shuffled(
        sim,
        vec![(stroll_around_poi(Memory::MeetingPoint, 0.4, 40), 2), (OneShot::boxed(SocializeAtBell), 2)],
    );
    let trade = ordered_gate(sim, Memory::InteractionTarget, trade_with_villager());
    vec![
        (2, gate),
        (10, show_trades_to_player(400, 1600)),
        (10, set_look_and_interact("minecraft:player", 4)),
        (2, set_walk_target_from_block_memory(Memory::MeetingPoint, SPEED, 6, 100, 200)),
        (3, give_gift_to_hero(100)),
        (3, validate_nearby_poi(|_, _, t| t == PoiType::Meeting, Memory::MeetingPoint)),
        (3, trade),
        full_look(sim),
        (99, update_activity_from_schedule()),
    ]
}

/// `getIdlePackage(speedModifier)`.
fn idle_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let idle = run_one(
        sim,
        Vec::new(),
        vec![
            (interact_with_type("minecraft:villager", 8, Memory::InteractionTarget, SPEED, 2), 2),
            (interact_with("minecraft:villager", 8, can_breed, can_breed, Memory::BreedTarget, SPEED, 2), 1),
            (interact_with_type("minecraft:cat", 8, Memory::InteractionTarget, SPEED, 2), 1),
            (village_bound_random_stroll(SPEED, 10, 7), 1),
            (set_walk_target_from_look_target(SPEED, 2), 1),
            (jump_on_bed(SPEED), 1),
            (DoNothing::boxed(30, 60), 1),
        ],
    );
    let trade = ordered_gate(sim, Memory::InteractionTarget, trade_with_villager());
    let love = ordered_gate(sim, Memory::BreedTarget, villager_make_love());
    vec![
        (2, idle.boxed()),
        (3, give_gift_to_hero(100)),
        (3, set_look_and_interact("minecraft:player", 4)),
        (3, show_trades_to_player(400, 1600)),
        (3, trade),
        (3, love),
        full_look(sim),
        (99, update_activity_from_schedule()),
    ]
}

/// `getPanicPackage(speedModifier)`.
fn panic_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let run = SPEED * 1.5;
    vec![
        (0, OneShot::boxed(VillagerCalmDown)),
        (1, set_walk_target_away_from(Memory::NearestHostile, run, 6, false)),
        (1, set_walk_target_away_from(Memory::HurtByEntity, run, 6, false)),
        (3, village_bound_random_stroll(run, 2, 2)),
        minimal_look(sim),
    ]
}

/// `getPreRaidPackage(speedModifier)`.
fn pre_raid_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    let gate = trigger_one_shuffled(
        sim,
        vec![
            (set_walk_target_from_block_memory(Memory::MeetingPoint, SPEED * 1.5, 2, 150, 200), 6),
            (village_bound_random_stroll(SPEED * 1.5, 10, 7), 2),
        ],
    );
    vec![
        (0, OneShot::boxed(RingBell)),
        (0, gate),
        minimal_look(sim),
        (99, OneShot::boxed(ResetRaidStatus)),
    ]
}

/// `getRaidPackage(speedModifier)`: its raid gates never open.
fn raid_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    vec![
        (0, OneShot::boxed(RaidGate("raidExistsAndNotVictory"))),
        (0, Behavior::new(CelebrateVillagersSurvivedRaid, Vec::new(), 600, 600).boxed()),
        (2, OneShot::boxed(RaidGate("raidExistsAndActive"))),
        minimal_look(sim),
        (99, OneShot::boxed(ResetRaidStatus)),
    ]
}

/// `getHidePackage(speedModifier)`.
fn hide_package(sim: &mut Sim) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    vec![(0, set_hidden_state(15, 3)), (1, locate_hiding_place(32, SPEED * 1.25, 2)), minimal_look(sim)]
}

fn secondary_poi(sim: &Sim, i: usize) -> &'static [&'static str] {
    sim.villager_profession(i).secondary_poi()
}

impl Sim {
    /// `Villager.BRAIN_PROVIDER.makeBrain` and `registerBrainGoals` up to its schedule: the
    /// activities for the villager's profession and age (each `RunOne` and gate seeding its own
    /// generator), then the sensors in order, each drawing its start delay from the villager's
    /// generator.
    fn villager_make_brain(&mut self, i: usize) -> Brain {
        let profession = self.villager_profession(i);
        let baby = self.living(i).is_baby();
        let mut acts: Vec<(Activity, Package, Conditions)> = Vec::new();
        if baby {
            acts.push((Activity::Play, play_package(self), Vec::new()));
        } else {
            let work = work_package(self, profession);
            acts.push((Activity::Work, work, vec![(Memory::JobSite, MemoryStatus::ValuePresent)]));
        }
        acts.push((Activity::Core, core_package(profession), Vec::new()));
        acts.push((Activity::Meet, meet_package(self), vec![(Memory::MeetingPoint, MemoryStatus::ValuePresent)]));
        acts.push((Activity::Rest, rest_package(self), Vec::new()));
        acts.push((Activity::Idle, idle_package(self), Vec::new()));
        acts.push((Activity::Panic, panic_package(self), Vec::new()));
        acts.push((Activity::PreRaid, pre_raid_package(self), Vec::new()));
        acts.push((Activity::Raid, raid_package(self), Vec::new()));
        acts.push((Activity::Hide, hide_package(self), Vec::new()));
        let mut b = Brain::new();
        let r = &mut self.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(NearestItemSensor));
        b.add_sensor(r, Box::new(NearestBedSensor::default()));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(villager_hostiles_sensor()));
        b.add_sensor(r, Box::new(VillagerBabiesSensor));
        b.add_sensor(r, Box::new(SecondaryPoiSensor { secondary: secondary_poi }));
        b.add_sensor(r, Box::new(GolemSensor::default()));
        for (a, list, conds) in acts {
            b.add_activity(a, list, conds, Vec::new());
        }
        b.finish();
        b.set_schedule(if baby { Schedule::BabyVillager } else { Schedule::Villager });
        let p = self.entities[i].block_pos();
        self.note(
            p,
            "a villager picks what to do (`RunOne`, gates) in orders drawn from generators the game seeds uniquely, \
             which the simulator cannot know",
        );
        b
    }

    /// `Villager.refreshBrain`: stops the old brain, makes a new one with its memories, and
    /// follows the schedule.
    pub fn villager_refresh_brain(&mut self, i: usize) {
        self.brain_rebuild(i, |s, i| s.villager_make_brain(i));
        self.brain_update_activity_from_schedule(i);
    }

    /// The villager state of mob `i`, if it is a villager.
    pub fn villager_ext(&self, i: usize) -> Option<&VillagerExt> {
        if !self.is_living(i) || self.living(i).mob.is_none() {
            return None;
        }
        self.mob_ext::<VillagerExt>(i)
    }

    /// The villager state of mob `i` to change; panics if it is not a villager.
    pub fn villager_ext_mut(&mut self, i: usize) -> &mut VillagerExt {
        self.mob_ext_mut::<VillagerExt>(i).expect("not a villager")
    }

    /// `getVillagerData`, the default for a mob that is not (yet) a villager.
    pub fn villager_data(&self, i: usize) -> VillagerData {
        self.villager_ext(i).map_or_else(VillagerData::default, |e| e.data)
    }

    pub fn villager_profession(&self, i: usize) -> Profession {
        self.villager_data(i).profession
    }

    /// `getVillagerXp`.
    pub fn villager_xp(&self, i: usize) -> i32 {
        self.villager_ext(i).map_or(0, |e| e.xp)
    }

    /// `setVillagerData`: a new profession forgets the offers.
    pub fn villager_set_data(&mut self, i: usize, data: VillagerData) {
        let e = self.villager_ext_mut(i);
        if e.data.profession != data.profession {
            e.offers = None;
        }
        e.data = data;
    }

    /// `setVillagerData(getVillagerData().withProfession(p))`.
    pub fn villager_set_profession(&mut self, i: usize, p: Profession) {
        let d = VillagerData { profession: p, ..self.villager_data(i) };
        self.villager_set_data(i, d);
    }

    /// `releasePoi(memory)`: frees the remembered point of interest if it is of the memory's
    /// kind.
    pub fn villager_release_poi(&mut self, i: usize, memory: Memory) {
        let Some(pos) = self.brain_of(i).and_then(|b| b.get_pos(memory)) else { return };
        let Some(t) = self.poi_type_at(pos) else { return };
        let ok = match memory {
            Memory::Home => t == PoiType::Home,
            Memory::JobSite => self.villager_profession(i).held_job_site(t),
            Memory::PotentialJobSite => t.is_acquirable_job_site(),
            Memory::MeetingPoint => t == PoiType::Meeting,
            _ => false,
        };
        if ok {
            self.poi_release(pos);
        }
    }

    /// `wantsToSpawnGolem(timestamp)`: slept within a day and no golem seen lately.
    pub fn villager_wants_to_spawn_golem(&self, i: usize) -> bool {
        let Some(b) = self.brain_of(i) else { return false };
        let t = self.time as i64;
        b.get_long(Memory::LastSlept).is_some_and(|s| t - s < 24000) && !b.has_memory(Memory::GolemDetectedRecently)
    }

    /// `spawnGolemIfNeeded(level, timestamp, villagersNeededToAgree)`.
    pub fn villager_spawn_golem_if_needed(&mut self, i: usize, _time: i64, needed: usize) {
        if !self.villager_wants_to_spawn_golem(i) {
            return;
        }
        let area = crate::mob::sensing::inflate(&self.entities[i].aabb(), 10.0, 10.0, 10.0);
        let nearby: Vec<usize> =
            self.living_in(&area, crate::mob::sensing::EntityFilter::Type("minecraft:villager"));
        let wanting = nearby.iter().filter(|&&j| self.villager_wants_to_spawn_golem(j)).take(5).count();
        if wanting < needed {
            return;
        }
        let start = self.entities[i].block_pos();
        if self.try_spawn_iron_golem(start).is_some() {
            for j in nearby {
                self.golem_detected(j);
            }
        }
    }

    /// `SpawnUtil.trySpawnMob(IRON_GOLEM, MOB_SUMMONED, level, start, 10, 8, 6,
    /// LEGACY_IRON_GOLEM, false)`.
    pub fn try_spawn_iron_golem(&mut self, start: Pos) -> Option<usize> {
        for _ in 0..10 {
            // RANDOM: `Mth.randomBetweenInclusive(random, -8, 8)` twice (dx, then dz) on
            // `level.getRandom()`.
            let dx = self.random.next_int(17) - 8;
            let dz = self.random.next_int(17) - 8;
            let mut pos = Pos::new(start.x + dx, start.y + 6, start.z + dz);
            // `moveToPossibleSpawnPosition`.
            let mut above = self.get(pos);
            let mut found = false;
            for _ in (-6..=6).rev() {
                pos = pos.below();
                let cur = self.get(pos);
                if self.legacy_iron_golem_can_spawn_on(cur, above) {
                    pos = pos.above();
                    found = true;
                    break;
                }
                above = cur;
            }
            if !found {
                continue;
            }
            // `EntityType.create(level, null, pos, reason, false, false)`: the constructor,
            // `snapTo` with a yaw from the level's generator, then `finalizeSpawn`.
            let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
            let opts = MobOptions { reason: None, ..Default::default() };
            let uid = self.summon_mob("minecraft:iron_golem", at, &opts)?;
            let g = self.index_of(uid)?;
            // RANDOM: `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`.
            let yaw = crate::minecart::wrap_degrees(self.random.next_float() * 360.0);
            {
                let l = self.living_mut(g);
                l.y_rot = yaw;
                l.y_rot_o = yaw;
                l.y_head_rot = yaw;
                l.y_body_rot = yaw;
            }
            let kind = self.mob_kind(g);
            kind.finalize_spawn(self, g, SpawnReason::MobSummoned);
            // `checkSpawnRules` (a walk target value of 0) and `IronGolem.checkSpawnObstruction`.
            if self.iron_golem_spawn_unobstructed(g) {
                self.note(start, "villagers summon an iron golem");
                // `playAmbientSound`: an iron golem has none, so nothing is drawn.
                return Some(g);
            }
            self.remove_entity(g);
        }
        None
    }

    /// `SpawnUtil.Strategy.LEGACY_IRON_GOLEM.canSpawnOn`.
    fn legacy_iron_golem_can_spawn_on(&self, s: rdk_core::data::StateId, above: rdk_core::data::StateId) -> bool {
        const EXCLUDED: [&str; 12] = [
            "minecraft:cobweb",
            "minecraft:cactus",
            "minecraft:glass_pane",
            "minecraft:conduit",
            "minecraft:ice",
            "minecraft:tnt",
            "minecraft:glowstone",
            "minecraft:beacon",
            "minecraft:sea_lantern",
            "minecraft:frosted_ice",
            "minecraft:tinted_glass",
            "minecraft:glass",
        ];
        let info = self.p.info(s);
        if EXCLUDED.contains(&info.id.as_str())
            || info.is_a("StainedGlassPaneBlock")
            || info.is_a("StainedGlassBlock")
            || info.is_a("LeavesBlock")
        {
            return false;
        }
        let above_ok = self.is_air(above) || self.p.info(above).is_a("LiquidBlock");
        above_ok && (self.p.has_flag(s, flags::SOLID) || info.id == "minecraft:powder_snow")
    }

    /// `NaturalSpawner.isValidEmptySpawnBlock` for an iron golem.
    fn valid_empty_spawn_block_for_golem(&self, pos: Pos, ignore_fluid: bool) -> bool {
        let s = self.get(pos);
        let info = self.p.info(s);
        let full = self.p.has_flag(s, flags::FULL_COLLISION);
        // `EntityType.isBlockDangerous`: an iron golem is not fire immune.
        let dangerous = crate::path::is_burning(self, s)
            || ["minecraft:wither_rose", "minecraft:sweet_berry_bush", "minecraft:cactus", "minecraft:powder_snow"]
                .contains(&info.id.as_str());
        !full
            && !self.p.has_flag(s, flags::SIGNAL_SOURCE)
            && (ignore_fluid || self.fluid(s).is_none())
            && !info.has_tag("minecraft:prevent_mob_spawning_inside")
            && !dangerous
    }

    /// `IronGolem.checkSpawnObstruction`.
    fn iron_golem_spawn_unobstructed(&self, g: usize) -> bool {
        let pos = self.entities[g].block_pos();
        let below = pos.below();
        let boxes = self.collision_boxes(self.get(below), below, &self.coll_ctx(g));
        if !crate::path::top_face_full(&boxes) {
            return false;
        }
        for k in 1..3 {
            if !self.valid_empty_spawn_block_for_golem(Pos::new(pos.x, pos.y + k, pos.z), false) {
                return false;
            }
        }
        if !self.valid_empty_spawn_block_for_golem(pos, true) {
            return false;
        }
        // `isUnobstructed(this)`: no other entity that blocks building (living entities and
        // the vehicles and blocks the simulator has) meets its box.
        let bb = self.entities[g].aabb();
        !self.entities.iter().enumerate().any(|(k, e)| {
            k != g
                && e.alive
                && matches!(
                    e.kind,
                    EntityKind::Living(_)
                        | EntityKind::FallingBlock { .. }
                        | EntityKind::Minecart(_)
                        | EntityKind::PrimedTnt { .. }
                        | EntityKind::Boat(_)
                        | EntityKind::EndCrystal { .. }
                )
                && intersects(&bb, &e.aabb())
        })
    }

    /// `gossip(level, target, timestamp)`: at most once a minute for either, takes up to ten
    /// gossips from the other and calls for a golem if five villagers about want one.
    pub fn villager_gossip(&mut self, i: usize, j: usize, time: i64) {
        let (Some(a), Some(b)) = (self.villager_ext(i), self.villager_ext(j)) else { return };
        let free = |last: i64| time < last || time >= last + 1200;
        if !(free(a.last_gossip_time) && free(b.last_gossip_time)) {
            return;
        }
        let source = b.gossips.clone();
        let mut mine = a.gossips.clone();
        // RANDOM: `transferFrom(target.gossips, this.random, 10)`: the villager's generator.
        mine.transfer_from(&source, &mut self.entities[i].random, 10);
        self.villager_ext_mut(i).gossips = mine;
        self.villager_ext_mut(i).last_gossip_time = time;
        self.villager_ext_mut(j).last_gossip_time = time;
        self.villager_spawn_golem_if_needed(i, time, 5);
    }

    /// `getPlayerReputation(player)`.
    pub fn villager_reputation(&self, i: usize, target: u64) -> i32 {
        self.villager_ext(i).map_or(0, |e| e.gossips.reputation(target, |_| true))
    }

    // The inventory (`SimpleContainer`).

    pub fn villager_slot(&self, i: usize, k: usize) -> Option<&Stack> {
        self.villager_ext(i)?.inventory[k].as_ref()
    }

    /// Takes `n` from slot `k`, emptying it at zero.
    pub fn villager_shrink_slot(&mut self, i: usize, k: usize, n: i32) {
        let slot = &mut self.villager_ext_mut(i).inventory[k];
        if let Some(s) = slot {
            s.count = s.count.saturating_sub(n.max(0) as u32);
            if s.count == 0 {
                *slot = None;
            }
        }
    }

    /// `countItem`.
    pub fn villager_count_item(&self, i: usize, id: &str) -> i32 {
        (0..8).filter_map(|k| self.villager_slot(i, k)).filter(|s| s.item == id).map(|s| s.count as i32).sum()
    }

    /// `removeItemType(item, count)`: from the first slots on.
    pub fn villager_remove_item_type(&mut self, i: usize, id: &str, mut count: i32) {
        for k in 0..8 {
            if count <= 0 {
                break;
            }
            let Some(s) = self.villager_slot(i, k) else { continue };
            if s.item != id {
                continue;
            }
            let take = count.min(s.count as i32);
            self.villager_shrink_slot(i, k, take);
            count -= take;
        }
    }

    /// `canAddItem`.
    pub fn villager_can_add_item(&self, i: usize, st: &Stack) -> bool {
        (0..8).any(|k| match self.villager_slot(i, k) {
            None => true,
            Some(s) => s.same_kind(st) && s.count < s.max,
        })
    }

    /// `addItem`: tops up stacks of the same kind, then fills the first empty slot; returns
    /// what did not fit.
    pub fn villager_add_item(&mut self, i: usize, mut st: Stack) -> Option<Stack> {
        let inv = &mut self.villager_ext_mut(i).inventory;
        for s in inv.iter_mut().flatten() {
            if st.count == 0 {
                break;
            }
            if s.same_kind(&st) {
                let diff = st.count.min(s.max.min(99).saturating_sub(s.count));
                s.count += diff;
                st.count -= diff;
            }
        }
        if st.count == 0 {
            return None;
        }
        if let Some(slot) = inv.iter_mut().find(|s| s.is_none()) {
            *slot = Some(st);
            return None;
        }
        Some(st)
    }

    fn villager_food_points(&self, i: usize) -> i32 {
        (0..8)
            .filter_map(|k| self.villager_slot(i, k))
            .filter_map(|s| villager_food(&s.item).map(|f| f * s.count as i32))
            .sum()
    }

    /// `hasExcessFood`.
    pub fn villager_has_excess_food(&self, i: usize) -> bool {
        self.villager_food_points(i) >= 24
    }

    /// `wantsMoreFood`.
    pub fn villager_wants_more_food(&self, i: usize) -> bool {
        self.villager_food_points(i) < 12
    }

    /// `hasFarmSeeds`.
    pub fn villager_has_farm_seeds(&self, i: usize) -> bool {
        (0..8).filter_map(|k| self.villager_slot(i, k)).any(|s| {
            crate::mob::goals::item_in_tag(self, s, "minecraft:villager_plantable_seeds")
        })
    }

    /// `Villager.canBreed`.
    pub fn villager_can_breed(&self, i: usize) -> bool {
        let Some(e) = self.villager_ext(i) else { return false };
        e.food_level + self.villager_food_points(i) >= 12 && !self.is_sleeping(i) && self.mob(i).age == 0
    }

    /// `eatAndDigestFood`: `eatUntilFull`, then digests 12.
    pub fn villager_eat_and_digest_food(&mut self, i: usize) {
        if self.villager_ext(i).is_none() {
            return;
        }
        let hungry = |s: &Sim| s.villager_ext(i).is_some_and(|e| e.food_level < 12);
        'eat: for k in 0..8 {
            if !hungry(self) {
                break;
            }
            let Some(st) = self.villager_slot(i, k).cloned() else { continue };
            let Some(n) = villager_food(&st.item) else { continue };
            let mut eaten = 0;
            for _ in 0..st.count {
                self.villager_ext_mut(i).food_level += n;
                eaten += 1;
                if !hungry(self) {
                    self.villager_shrink_slot(i, k, eaten);
                    break 'eat;
                }
            }
            self.villager_shrink_slot(i, k, eaten);
        }
        self.villager_ext_mut(i).food_level -= 12;
    }

    /// `BehaviorUtils.throwItem(entity, stack, targetPos)`: from just below its eyes, at 0.3
    /// blocks a tick toward the target, picked up after 10 ticks.
    pub fn villager_throw_item(&mut self, i: usize, st: Stack, target: [f64; 3]) {
        let p = self.entities[i].pos;
        let at = [p[0], self.eye_y(i) - 0.3, p[2]];
        let k = self.spawn_item(at, st, 10);
        let d = [target[0] - p[0], target[1] - p[1], target[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let v = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len * 0.3, d[1] / len * 0.3, d[2] / len * 0.3] };
        self.entities[k].vel = v;
    }

    /// `TradeWithVillager.throwHalfStack`: the first stack of the items over half full (or 24)
    /// gives half (or the rest over 24) to `target`.
    pub fn villager_throw_half_stack(&mut self, i: usize, items: impl Fn(&str) -> bool, target: usize) {
        for k in 0..8 {
            let Some(s) = self.villager_slot(i, k) else { continue };
            if !items(&s.item) {
                continue;
            }
            let count = if s.count > s.max / 2 {
                s.count / 2
            } else if s.count > 24 {
                s.count - 24
            } else {
                continue;
            };
            let id = s.item.clone();
            self.villager_shrink_slot(i, k, count as i32);
            let st = self.villager_stack(&id, count as i32);
            let to = self.entities[target].pos;
            self.villager_throw_item(i, st, to);
            return;
        }
    }

    /// `VillagerMakeLove.breed`: the child (from `getBreedOffspring`), both parents set to
    /// 6000, the child to -24000 where the first parent stands.
    pub fn villager_breed(&mut self, i: usize, j: usize) -> Option<usize> {
        // `getBreedOffspring`.
        // RANDOM: `this.random.nextDouble()`: the type from the biome, this or the partner.
        let roll = self.entities[i].random.next_double();
        let kind = if roll < 0.5 {
            let p = self.entities[i].block_pos();
            self.note(p, "a villager child takes its type from the biome, which the simulator takes as plains");
            VillagerType::Plains
        } else if roll < 0.75 {
            self.villager_data(i).kind
        } else {
            self.villager_data(j).kind
        };
        let at = self.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = self.summon_mob("minecraft:villager", at, &opts)?;
        let c = self.index_of(uid)?;
        let d = VillagerData { kind, profession: Profession::None, ..self.villager_data(c) };
        self.villager_set_data(c, d);
        self.villager_ext_mut(c).finalized = true;
        self.mob_set_age(i, 6000);
        self.mob_set_age(j, 6000);
        self.mob_set_age(c, -24000);
        // `snapTo(source.getX(), getY(), getZ(), 0, 0)`.
        let l = self.living_mut(c);
        l.y_rot = 0.0;
        l.y_rot_o = 0.0;
        l.x_rot = 0.0;
        l.x_rot_o = 0.0;
        // Entity event 12, hearts, only for clients.
        Some(c)
    }

    /// `getOffers`: made on first asking (`updateTrades`).
    pub fn villager_offers(&mut self, i: usize) -> Vec<MerchantOffer> {
        if self.villager_ext(i).is_none() {
            return Vec::new();
        }
        if self.villager_ext(i).is_some_and(|e| e.offers.is_none()) {
            self.villager_ext_mut(i).offers = Some(Vec::new());
            self.villager_update_trades(i);
        }
        self.villager_ext(i).and_then(|e| e.offers.clone()).unwrap_or_default()
    }

    /// `updateTrades`: the trade set of the profession's level.
    pub fn villager_update_trades(&mut self, i: usize) {
        let d = self.villager_data(i);
        let Some(set) = d.profession.trades(d.level) else { return };
        let mut offers = self.villager_ext(i).and_then(|e| e.offers.clone()).unwrap_or_default();
        let at = self.entities[i].block_pos();
        self.add_offers_from_trade_set(&mut offers, &set, d.kind, at);
        self.villager_ext_mut(i).offers = Some(offers);
    }

    fn villager_offers_mut(&mut self, i: usize) -> &mut Vec<MerchantOffer> {
        self.villager_offers(i);
        self.villager_ext_mut(i).offers.as_mut().expect("made")
    }

    /// `shouldRestock(level)`.
    pub fn villager_should_restock(&mut self, i: usize) -> bool {
        let game_time = self.time as i64;
        let current_day = self.clock().div_euclid(24000);
        let e = self.villager_ext(i).expect("villager");
        let mut new_day = game_time > e.last_restock_game_time + 12000;
        new_day |= e.last_restock_check_day > 0 && current_day > e.last_restock_check_day;
        let e = self.villager_ext_mut(i);
        e.last_restock_check_day = current_day;
        if new_day {
            e.last_restock_game_time = game_time;
            e.restocks_today = 0;
        }
        let e = self.villager_ext(i).expect("villager");
        let allowed = e.restocks_today == 0 || e.restocks_today < 2 && game_time > e.last_restock_game_time + 2400;
        allowed && self.villager_offers(i).iter().any(|o| o.needs_restock())
    }

    /// `restock`.
    pub fn villager_restock(&mut self, i: usize) {
        for o in self.villager_offers_mut(i).iter_mut() {
            o.update_demand();
        }
        for o in self.villager_offers_mut(i).iter_mut() {
            o.reset_uses();
        }
        let t = self.time as i64;
        let e = self.villager_ext_mut(i);
        e.last_restock_game_time = t;
        e.restocks_today += 1;
    }

    /// `playWorkSound`: the pitch is drawn when the profession has a work sound.
    pub fn villager_play_work_sound(&mut self, i: usize) {
        if self.villager_profession(i).has_work_sound() {
            // RANDOM: `getVoicePitch()`: two floats from the villager's generator.
            self.voice_pitch(i);
        }
    }

    /// `rewardTradeXp(offer)` for a trade that has been made: three to six experience, more on
    /// levelling up.
    pub fn villager_reward_trade_xp(&mut self, i: usize, offer: &MerchantOffer) {
        // RANDOM: `3 + this.random.nextInt(4)`.
        let mut pop = 3 + self.entities[i].random.next_int(4);
        self.villager_ext_mut(i).xp += offer.xp;
        let d = self.villager_data(i);
        let xp = self.villager_xp(i);
        let should_level = VillagerData::can_level_up(d.level) && xp >= VillagerData::max_xp_per_level(d.level);
        if should_level {
            self.villager_set_data(i, VillagerData { level: d.level + 1, ..d });
            self.villager_update_trades(i);
            let uid = self.entities[i].uid;
            self.add_effect(uid, "minecraft:regeneration", 200, 0);
            pop += 5;
        }
        if offer.reward_exp {
            let p = self.entities[i].pos;
            self.new_orb([p[0], p[1] + 0.5, p[2]], [p[0], p[1] + 0.5, p[2]], pop);
        }
    }
}

impl MobKind for Villager {
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let mut b = sim.villager_make_brain(i);
        // `registerBrainGoals`: `updateActivityFromSchedule`.
        let pos = sim.entities[i].block_pos();
        let scheduled = b.schedule().map_or(Activity::Idle, |s| sim.scheduled_activity(s, pos));
        b.update_activity_from_schedule(sim.time as i64, scheduled);
        Some(b)
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(VillagerExt::default()))
    }

    /// `AbstractVillager`'s and `Villager`'s constructors: fire paths cost, the navigation
    /// opens doors, floats and wants paths of 48; it picks up loot.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(crate::path::PathType::FireInNeighbor, 16.0);
        m.set_malus(crate::path::PathType::Fire, -1.0);
        m.can_pick_up_loot = true;
        let pm = sim.path_mob(i);
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_open_doors(true);
            n.set_can_float(true);
            n.set_required_path_length(&pm, 48.0);
        }
    }

    /// `Villager.finalizeSpawn`: a bred villager loses its profession; the type comes from the
    /// biome (plains in the simulator) unless already set; then `Mob.finalizeSpawn`.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if reason == SpawnReason::Breeding {
            sim.villager_set_profession(i, Profession::None);
        }
        if !sim.villager_ext(i).is_some_and(|e| e.finalized) {
            let p = sim.entities[i].block_pos();
            sim.note(p, "a villager takes its type from the biome, which the simulator takes as plains");
            let d = VillagerData { kind: VillagerType::Plains, ..sim.villager_data(i) };
            sim.villager_set_data(i, d);
            sim.villager_ext_mut(i).finalized = true;
        }
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Villager.customServerAiStep`: the brain, then one tick in a hundred a raid check (from
    /// the villager's generator) that never finds a raid.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.villager_ext(i).is_none() {
            return;
        }
        if !sim.mob(i).no_ai {
            // RANDOM: `this.random.nextInt(100) == 0`: `getRaidAt` is null.
            sim.entities[i].random.next_int(100);
        }
    }

    /// `Villager.tick` after `super.tick`: the unhappy counter, and gossip decays once a day.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !sim.is_living(i) || sim.villager_ext(i).is_none() {
            return;
        }
        let t = sim.time as i64;
        let e = sim.villager_ext_mut(i);
        if e.unhappy_counter > 0 {
            e.unhappy_counter -= 1;
        }
        if e.last_gossip_decay_time == 0 {
            e.last_gossip_decay_time = t;
        } else if t >= e.last_gossip_decay_time + 24000 {
            e.gossips.decay();
            e.last_gossip_decay_time = t;
        }
    }

    /// `getAmbientSound`: none while asleep.
    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        !sim.is_sleeping(i)
    }

    /// `Villager.removeWhenFarAway`: never.
    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }

    /// `Villager.BABY_DIMENSIONS`.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.49, 0.98, 0.63))
    }

    /// `Villager.wantsToPickUp`: what villagers pick up, food, or what the profession asks
    /// for, if it fits.
    fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> Option<bool> {
        let wanted = crate::mob::goals::item_in_tag(sim, stack, "minecraft:villager_picks_up")
            || villager_food(&stack.item).is_some()
            || sim.villager_profession(i).requested_items().contains(&stack.item.as_str());
        Some(wanted && sim.villager_can_add_item(i, stack))
    }

    /// `InventoryCarrier.pickUpItem`.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        let EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
        let stack = stack.clone();
        if !sim.villager_can_add_item(i, &stack) {
            return;
        }
        match sim.villager_add_item(i, stack) {
            None => sim.entities[item].alive = false,
            Some(rest) => {
                if let EntityKind::Item { stack, .. } = &mut sim.entities[item].kind {
                    stack.count = rest.count;
                }
            }
        }
    }

    /// `Villager.ageBoundaryReached`: a new brain for the new age.
    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        if sim.brain_of(i).is_some() && sim.villager_ext(i).is_some() {
            sim.villager_refresh_brain(i);
        }
    }

    /// `Villager.readAdditionalSaveData`: a new brain (after `AgeableMob`'s `setAge`, which
    /// `summon_mob` has run).
    fn loaded(&self, sim: &mut Sim, i: usize) {
        sim.villager_refresh_brain(i);
    }

    /// `Villager.startSleeping`: remembers when, and stops walking.
    fn started_sleeping(&self, sim: &mut Sim, i: usize) {
        let t = sim.time as i64;
        if let Some(b) = sim.brain_of_mut(i) {
            b.set(Memory::LastSlept, MemoryValue::Long(t));
            b.erase(Memory::WalkTarget);
            b.erase(Memory::CantReachWalkTargetSince);
        }
    }

    /// `Villager.stopSleeping`: remembers when it woke.
    fn stopped_sleeping(&self, sim: &mut Sim, i: usize) {
        let t = sim.time as i64;
        if let Some(b) = sim.brain_of_mut(i) {
            b.set(Memory::LastWoken, MemoryValue::Long(t));
        }
    }

    /// `Villager.setLastHurtByMob`: the attacker gets a minor negative gossip of 25.
    fn after_actually_hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, _damage: f32) {
        if let Some(by) = src.causing
            && sim.index_of(by).is_some_and(|j| sim.is_living(j))
        {
            sim.villager_ext_mut(i).gossips.add(by, GossipType::MinorNegative, 25);
        }
    }

    /// `Villager.die`: witnesses hear of the murderer (a major negative gossip of 25), then
    /// it gives up its points of interest.
    fn died(&self, sim: &mut Sim, i: usize, src: &DamageSource) {
        if let Some(by) = src.causing {
            let witnesses: Vec<usize> =
                sim.visible_entities(i).unwrap_or_default().iter().filter_map(|&u| sim.index_of(u)).collect();
            for w in witnesses {
                if sim.villager_ext(w).is_some() {
                    sim.villager_ext_mut(w).gossips.add(by, GossipType::MajorNegative, 25);
                }
            }
        }
        for m in [Memory::Home, Memory::JobSite, Memory::PotentialJobSite, Memory::MeetingPoint] {
            sim.villager_release_poi(i, m);
        }
    }

    fn player_reputation(&self, sim: &Sim, i: usize, player: usize) -> i32 {
        sim.villager_reputation(i, sim.entities[player].uid)
    }

    fn wants_to_spawn_golem(&self, sim: &Sim, i: usize, _game_time: u64) -> bool {
        sim.villager_wants_to_spawn_golem(i)
    }
}
