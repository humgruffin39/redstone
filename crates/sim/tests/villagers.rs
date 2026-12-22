//! Villagers: their brain (sensors, schedule), points of interest, professions, farming,
//! breeding, golems, trades and gossip. Expected draws and outcomes are worked out from the
//! game's Java (named in each test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::brain::{Activity, Brain, Memory, MemoryValue, WalkTarget};
use rdk_sim::mob::kinds::villager::{GossipType, Profession, VillagerExt};
use rdk_sim::poi::PoiType;
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A sim with no random ticks and a stone floor with grass on top from -16 to 16 at y 0;
    /// seeded with `seed`, or left with the generators `Sim::new` makes for `None`.
    fn new(seed: Option<u64>) -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        if let Some(s) = seed {
            sim.seed(s);
        }
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "grass_block[snowy=false]");
            }
        }
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn block(&self, at: (i32, i32, i32)) -> String {
        let s = self.sim.get(Pos::new(at.0, at.1, at.2));
        let b = self.sim.data().block_of(s);
        let age = self.sim.data().get(s, "age").map(|a| format!("[age={a}]")).unwrap_or_default();
        format!("{}{age}", b.id)
    }

    /// A bed whose head is at `at`, facing north (the foot one block south).
    fn bed(&mut self, at: (i32, i32, i32)) {
        self.put(at, "red_bed[facing=north,part=head,occupied=false]");
        self.put((at.0, at.1, at.2 + 1), "red_bed[facing=north,part=foot,occupied=false]");
    }

    fn villager(&mut self, at: [f64; 3], age: Option<i32>) -> u64 {
        let opts = MobOptions { age, ..Default::default() };
        self.sim.summon_mob("villager", at, &opts).expect("a villager")
    }

    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn brain(&self, uid: u64) -> &Brain {
        self.sim.brain(self.idx(uid))
    }

    fn ext(&self, uid: u64) -> &VillagerExt {
        self.sim.villager_ext(self.idx(uid)).expect("a villager")
    }

    fn give(&mut self, uid: u64, id: &str, count: u32) {
        let i = self.idx(uid);
        let st = Stack { item: id.into(), count, max: 64, components: None };
        assert!(self.sim.villager_add_item(i, st).is_none());
    }

    fn count(&self, id: &str) -> usize {
        self.sim.entities().iter().filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == id)).count()
    }
}

/// `Villager.BRAIN_PROVIDER.makeBrain`: after `LivingEntity`'s constructor (two `nextLong`s
/// of the entity's own setup, then the yaw), the `Brain` constructor makes the nine sensors in
/// `SENSOR_TYPES` order, each drawing `nextInt(scanRate)` from the villager's generator. The
/// `RunOne`s and gates draw nothing from it, and `registerBrainGoals` sets the adult schedule.
#[test]
fn a_villager_draws_its_sensor_delays_when_made() {
    let mut t = T::new(None);
    let uid = t.villager([0.5, 1.0, 0.5], None);
    let mut seeds = LegacyRandom::new(1);
    let mut r = LegacyRandom::new(seeds.next_long());
    r.next_long();
    r.next_long();
    r.next_float();
    let timers = t.brain(uid).sensor_timers();
    let names: Vec<&str> = timers.iter().map(|s| s.0).collect();
    assert_eq!(
        names,
        [
            "NearestLivingEntitySensor",
            "PlayerSensor",
            "NearestItemSensor",
            "NearestBedSensor",
            "HurtBySensor",
            "VillagerHostilesSensor",
            "VillagerBabiesSensor",
            "SecondaryPoiSensor",
            "GolemSensor"
        ]
    );
    // `Sensor.DEFAULT_SCAN_RATE` 20; `SecondaryPoiSensor` 40 and `GolemSensor` 200.
    assert_eq!(timers.iter().map(|s| s.1).collect::<Vec<_>>(), [20, 20, 20, 20, 20, 20, 20, 40, 200]);
    let delays: Vec<i64> = timers.iter().map(|s| r.next_int(s.1) as i64).collect();
    assert_eq!(timers.iter().map(|s| s.2).collect::<Vec<_>>(), delays);
    assert_eq!(t.sim.entity_random(uid).unwrap().next_long(), r.next_long());
    assert!(t.brain(uid).is_active(Activity::Core));
    assert_eq!(t.ext(uid).data.profession, Profession::None);
}

/// `Brain.updateActivityFromSchedule` with `VILLAGER_ACTIVITY` (`IDLE` from 10, `WORK` from
/// 2000, `MEET` from 9000, `IDLE` from 11000, `REST` from 12000) and `BABY_VILLAGER_ACTIVITY`
/// (`PLAY` from 3000 to 6000): an adult with no job site cannot `WORK` (it needs `JOB_SITE`)
/// and stays idle; at night it rests; a baby plays in the morning.
#[test]
fn a_villager_follows_its_schedule() {
    let mut t = T::new(Some(1));
    t.sim.set_clock(2500);
    let adult = t.villager([0.5, 1.0, 0.5], None);
    let baby = t.villager([4.5, 1.0, 0.5], Some(-24000));
    t.sim.run(1);
    assert_eq!(t.brain(adult).active_non_core_activity(), Some(Activity::Idle));
    t.sim.set_clock(3500);
    t.sim.run(25);
    assert_eq!(t.brain(baby).active_non_core_activity(), Some(Activity::Play));
    t.sim.set_clock(12500);
    t.sim.run(25);
    assert_eq!(t.brain(adult).active_non_core_activity(), Some(Activity::Rest));
    assert_eq!(t.brain(baby).active_non_core_activity(), Some(Activity::Rest));
}

/// `AcquirePoi` (core, priority 6) finds the free composter, takes its ticket and remembers
/// it as `POTENTIAL_JOB_SITE`; `GoToPotentialJobSite` walks there and
/// `AssignProfessionFromJobSite`, within 2 of its center, makes it `JOB_SITE` and, as the
/// villager is unemployed, makes it a farmer (the profession whose `heldJobSite` is the
/// farmer point of interest), rebuilding its brain.
#[test]
fn a_villager_claims_a_job_site_and_takes_its_profession() {
    let mut t = T::new(Some(3));
    t.sim.set_clock(1000);
    t.put((5, 1, 0), "composter[level=0]");
    assert_eq!(t.sim.poi_type_at(Pos::new(5, 1, 0)), Some(PoiType::Farmer));
    let uid = t.villager([0.5, 1.0, 0.5], None);
    let mut done = false;
    for _ in 0..1200 {
        t.sim.run(1);
        if t.ext(uid).data.profession == Profession::Farmer {
            done = true;
            break;
        }
    }
    assert!(done, "the villager never became a farmer");
    assert_eq!(t.brain(uid).get_pos(Memory::JobSite), Some(Pos::new(5, 1, 0)));
    assert!(!t.brain(uid).has_memory(Memory::PotentialJobSite));
    assert_eq!(t.sim.poi_free_tickets(Pos::new(5, 1, 0)), 0);
}

/// `HarvestFarmland` (work, in the `RunOne`): a farmer standing by ripe wheat on farmland breaks
/// it (`destroyBlock` with drops) and sows the empty farmland from its seeds
/// (`villager_plantable_seeds`), a fresh wheat crop of age 0.
#[test]
fn a_farmer_harvests_and_replants() {
    let mut t = T::new(Some(5));
    t.sim.set_clock(2500);
    t.put((4, 1, 4), "composter[level=0]");
    for x in -2..=2 {
        for z in -2..=2 {
            t.put((x, 0, z), "farmland[moisture=7]");
            t.put((x, 1, z), "wheat[age=7]");
        }
    }
    let uid = t.villager([3.5, 1.0, 0.5], None);
    let i = t.idx(uid);
    t.sim.villager_set_profession(i, Profession::Farmer);
    t.sim.villager_refresh_brain(i);
    t.sim.brain_mut(i).set(Memory::JobSite, MemoryValue::Pos(Pos::new(4, 1, 4)));
    t.give(uid, "minecraft:wheat_seeds", 32);
    let ripe = |t: &T| {
        (-2..=2)
            .flat_map(|x| (-2..=2).map(move |z| (x, z)))
            .filter(|&(x, z)| t.block((x, 1, z)) == "minecraft:wheat[age=7]")
            .count()
    };
    let young = |t: &T| {
        (-2..=2)
            .flat_map(|x| (-2..=2).map(move |z| (x, z)))
            .filter(|&(x, z)| t.block((x, 1, z)) == "minecraft:wheat[age=0]")
            .count()
    };
    for _ in 0..4000 {
        t.sim.run(1);
        if young(&t) > 0 {
            break;
        }
    }
    assert!(ripe(&t) < 25, "nothing was harvested");
    assert!(young(&t) > 0, "nothing was replanted");
}

/// `VillagerMakeLove`: two adults that `canBreed` (12 food points: three bread each) meet
/// (`InteractWith` with `BREED_TARGET` in the idle `RunOne`), walk together for 275 to 324
/// ticks, then eat (`eatAndDigestFood`) and, with a free bed reachable within 48
/// (`takeVacantBed`, after both have claimed one as `HOME`), have a child of age -24000 whose
/// home is that bed; both parents are set to age 6000.
#[test]
fn villagers_breed_when_there_is_a_free_bed() {
    let mut t = T::new(Some(7));
    t.sim.set_clock(100);
    for x in [-6, -3, 0, 3, 6] {
        t.bed((x, 1, -8));
    }
    let a = t.villager([0.5, 1.0, 0.5], None);
    let b = t.villager([2.5, 1.0, 0.5], None);
    t.give(a, "minecraft:bread", 3);
    t.give(b, "minecraft:bread", 3);
    let mut child = None;
    for _ in 0..10000 {
        t.sim.run(1);
        if t.count("minecraft:villager") > 2 {
            child = t
                .sim
                .entities()
                .iter()
                .find(|e| {
                    e.alive
                        && e.uid != a
                        && e.uid != b
                        && matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:villager")
                })
                .map(|e| e.uid);
            break;
        }
    }
    let child = child.expect("no child was born");
    let ci = t.idx(child);
    // Set to -24000 and 6000 during a brain tick; `AgeableMob.aiStep` (after
    // `customServerAiStep`) then moves each one tick toward zero if it has not ticked yet.
    assert!((-24000..=-23999).contains(&t.sim.mob(ci).age));
    assert!((5999..=6000).contains(&t.sim.mob(t.idx(a)).age));
    assert!((5999..=6000).contains(&t.sim.mob(t.idx(b)).age));
    let home = t.brain(child).get_pos(Memory::Home).expect("the child's bed");
    assert_eq!(t.sim.poi_type_at(home), Some(PoiType::Home));
    assert_eq!(t.ext(child).data.profession, Profession::None);
    // `getBreedOffspring` then `setAge(-24000)`: the baby brain plays.
    assert_eq!(t.brain(child).schedule(), Some(rdk_sim::mob::brain::Schedule::BabyVillager));
}

/// `VillagerPanicTrigger.tick`: every 100 ticks of game time a panicking villager calls
/// `spawnGolemIfNeeded(level, time, 3)`. Three villagers that slept within the day
/// (`LAST_SLEPT`) and saw no golem want one, so `SpawnUtil.trySpawnMob` places an iron golem
/// within 8 blocks, and every villager about remembers `GOLEM_DETECTED_RECENTLY`. (In a pen, so
/// that fleeing the zombie does not take them more than 10 blocks apart.)
#[test]
fn panicking_villagers_summon_an_iron_golem() {
    let mut t = T::new(Some(9));
    t.sim.set_clock(13000);
    // A pen two blocks high keeps them together as they flee.
    for k in -5..=5 {
        for y in 1..=2 {
            for at in [(k, y, -5), (k, y, 5), (-5, y, k), (5, y, k)] {
                t.put(at, "stone");
            }
        }
    }
    let vs: Vec<u64> =
        [[0.5, 1.0, 0.5], [1.5, 1.0, 2.5], [-1.5, 1.0, 1.5]].iter().map(|&p| t.villager(p, None)).collect();
    let now = t.sim.game_time() as i64;
    for &v in &vs {
        let i = t.idx(v);
        t.sim.brain_mut(i).set(Memory::LastSlept, MemoryValue::Long(now));
    }
    t.sim.summon_mob("zombie", [3.5, 1.0, -3.5], &MobOptions::default()).expect("a zombie");
    for _ in 0..400 {
        t.sim.run(1);
        if t.count("minecraft:iron_golem") > 0 {
            break;
        }
    }
    assert_eq!(t.count("minecraft:iron_golem"), 1);
    assert!(vs.iter().any(|&v| t.brain(v).has_memory(Memory::GolemDetectedRecently)));
}

/// `AbstractVillager.addOffersFromTradeSet` for a farmer of level 1: the trade set
/// `minecraft:farmer/level_1` offers its `amount` (2), drawing `nextInt(leftover.size())` from the
/// random sequence `trade_set/farmer/level_1` and removing each pick
/// (`addOffersFromItemListingsWithoutDuplicates`); none of its trades draws anything more.
#[test]
fn a_farmers_first_trades_follow_the_trade_sets_sequence() {
    let mut t = T::new(Some(11));
    let uid = t.villager([0.5, 1.0, 0.5], None);
    let i = t.idx(uid);
    t.sim.villager_set_profession(i, Profession::Farmer);
    let set = data().registry_tag("minecraft:villager_trade", "minecraft:farmer/level_1").to_vec();
    assert_eq!(set.len(), 5);
    let expected: Vec<String> = t.sim.with_random_sequence("minecraft:trade_set/farmer/level_1", |next| {
        let mut left = set.clone();
        (0..2).map(|_| left.remove(next(left.len() as i32) as usize)).collect()
    });
    let offers = t.sim.villager_offers(i);
    assert_eq!(offers.iter().map(|o| o.trade.to_string()).collect::<Vec<_>>(), expected);
    // `farmer/1/wheat_emerald`: 20 wheat for an emerald, 16 uses, 2 xp, a discount of 0.05.
    if let Some(o) = offers.iter().find(|o| o.trade == "minecraft:farmer/1/wheat_emerald") {
        assert_eq!((o.cost_a.item.as_str(), o.cost_a.count), ("minecraft:wheat", 20));
        assert_eq!((o.result.item.as_str(), o.result.count), ("minecraft:emerald", 1));
        assert_eq!((o.max_uses, o.xp, o.price_multiplier), (16, 2, 0.05));
    }
    // Asking again makes nothing new.
    assert_eq!(t.sim.villager_offers(i), offers);
}

/// The stored enchantment of an enchanted book, as `(id, level)`.
fn stored_enchantment(st: &Stack) -> Option<(String, i32)> {
    use rdk_core::nbt::{Nbt, from_snbt};
    let Ok(Nbt::Compound(m)) = from_snbt(st.components.as_deref()?) else { return None };
    let Some(Nbt::Compound(e)) = m.get("minecraft:stored_enchantments") else { return None };
    let e = match e.get("levels") {
        Some(Nbt::Compound(l)) => l.clone(),
        _ => e.clone(),
    };
    assert_eq!(e.len(), 1);
    e.into_iter().next().and_then(|(k, v)| match v {
        Nbt::Int(n) => Some((k, n)),
        _ => None,
    })
}

/// A librarian's first trades: `librarian/1/emerald_and_book_enchanted_book` runs
/// `EnchantRandomlyFunction` on a book from the set's own sequence (`Util.getRandomSafe` over
/// `#minecraft:tradeable`, `Mth.nextInt` for the level), which adds `ADDITIONAL_TRADE_COST`
/// (`2 + nextInt(5 + level * 10) + 3 * level`) since the trade context allows it; `getOffer`
/// takes it off, doubles it for `#minecraft:double_trade_price`, and asks that many emeralds
/// (at most 64) and a book. The trades a structure offers find none in the simulator's world.
#[test]
fn a_librarians_enchanted_book_is_drawn_from_the_trade_sets_sequence() {
    let d = data();
    let tradeable = d.registry_tag("minecraft:enchantment", "minecraft:tradeable").to_vec();
    let doubled = d.registry_tag("minecraft:enchantment", "minecraft:double_trade_price").to_vec();
    let set = d.registry_tag("minecraft:villager_trade", "minecraft:librarian/level_1").to_vec();
    let mut books = 0;
    for seed in 0..40 {
        let mut t = T::new(Some(seed));
        let uid = t.villager([0.5, 1.0, 0.5], None);
        let i = t.idx(uid);
        t.sim.villager_set_profession(i, Profession::Librarian);
        type Want = (String, i32, Option<(String, i32)>);
        let expected: Vec<Want> = t.sim.with_random_sequence("minecraft:trade_set/librarian/level_1", |next| {
            let mut left = set.clone();
            let mut out = Vec::new();
            while out.len() < 2 && !left.is_empty() {
                let key = left.remove(next(left.len() as i32) as usize);
                match key.as_str() {
                    "minecraft:librarian/1/paper_emerald" => out.push((key, 24, None)),
                    "minecraft:librarian/1/emerald_bookshelf" => out.push((key, 9, None)),
                    "minecraft:librarian/1/emerald_and_book_enchanted_book" => {
                        let id = tradeable[next(tradeable.len() as i32) as usize].clone();
                        let e = d.enchantments.get(&id).expect("the enchantment");
                        let (lo, hi) = (e.min_level(), e.max_level);
                        let level = if lo >= hi { lo } else { next(hi - lo + 1) + lo };
                        let mut cost = 2 + next(5 + level * 10) + 3 * level;
                        if doubled.contains(&id) {
                            cost *= 2;
                        }
                        out.push((key, cost.min(64), Some((id, level))));
                    }
                    _ => {}
                }
            }
            out
        });
        let offers = t.sim.villager_offers(i);
        let got: Vec<Want> =
            offers.iter().map(|o| (o.trade.to_string(), o.cost_a.count, stored_enchantment(&o.result))).collect();
        assert_eq!(got, expected, "seed {seed}");
        for o in &offers {
            if o.result.item == "minecraft:enchanted_book" {
                books += 1;
                assert_eq!(o.cost_b.as_ref().map(|b| (b.item.as_str(), b.count)), Some(("minecraft:book", 1)));
                assert_eq!((o.max_uses, o.xp, o.price_multiplier), (12, 1, 0.2));
                assert!(!o.result.components.as_deref().unwrap_or("").contains("additional_trade_cost"));
            }
        }
    }
    assert!(books > 0, "no seed offered a book");
}

/// A leatherworker's dyed armor: `SetRandomDyesFunction` mixes 1 + binomial(2, 0.75) dyes onto a
/// single piece, and the `filtered` check that follows keeps it since it is dyed.
#[test]
fn a_leatherworkers_armor_comes_dyed() {
    let mut dyed = 0;
    for seed in 0..20 {
        let mut t = T::new(Some(seed));
        let uid = t.villager([0.5, 1.0, 0.5], None);
        let i = t.idx(uid);
        t.sim.villager_set_profession(i, Profession::Leatherworker);
        let offers = t.sim.villager_offers(i);
        assert_eq!(offers.len(), 2);
        for o in offers.iter().filter(|o| o.result.item.starts_with("minecraft:leather_")) {
            dyed += 1;
            assert_eq!(o.result.count, 1);
            assert!(
                o.result.components.as_deref().is_some_and(|c| c.contains("minecraft:dyed_color")),
                "{:?}",
                o.result
            );
        }
    }
    assert!(dyed > 0, "no seed offered dyed armor");
}

/// `Villager.maybeDecayGossip` from `tick`: once a day (24000 ticks after the last decay)
/// `GossipContainer.decay` takes `decayPerDay` off each gossip: 20 from a minor negative one,
/// so 25 becomes 5, and 5 is then below the next decay's... gone after the second.
#[test]
fn gossip_decays_once_a_day() {
    let mut t = T::new(Some(13));
    let uid = t.villager([0.5, 1.0, 0.5], None);
    let i = t.idx(uid);
    t.sim.run(1);
    let now = t.sim.game_time() as i64;
    let e = t.sim.villager_ext_mut(i);
    e.gossips.add(42, GossipType::MinorNegative, 25);
    e.last_gossip_decay_time = now - 23995;
    t.sim.run(4);
    assert_eq!(t.ext(uid).gossips.get(42, GossipType::MinorNegative), 25);
    t.sim.run(2);
    assert_eq!(t.ext(uid).gossips.get(42, GossipType::MinorNegative), 5);
    let last = t.ext(uid).last_gossip_decay_time;
    t.sim.villager_ext_mut(i).last_gossip_decay_time = last - 24000;
    t.sim.run(1);
    // 5 - 20 is below `DISCARD_THRESHOLD`, so the gossip is dropped.
    assert_eq!(t.ext(uid).gossips.get(42, GossipType::MinorNegative), 0);
}

#[test]
fn a_bench_bed_click_wakes_a_villager_from_either_half() {
    let head = Pos::new(0, 1, 0);
    let foot = Pos::new(0, 1, 1);
    for click in [head, foot] {
        let mut t = T::new(Some(1));
        t.bed((0, 1, 0));
        let v = t.villager([0.5, 1.0, 0.5], None);
        let i = t.idx(v);
        assert!(t.sim.start_sleeping(i, head));
        assert!(t.sim.is_sleeping(i));
        assert!(t.sim.use_block(click, Dir::North));
        assert!(!t.sim.is_sleeping(i));
        assert_eq!(t.sim.get(head), t.s("red_bed[facing=north,part=head,occupied=false]"));
        assert_eq!(t.sim.get(foot), t.s("red_bed[facing=north,part=foot,occupied=false]"));
    }
}

#[test]
fn a_bench_bed_click_ignores_a_mismatched_foot() {
    let head = Pos::new(0, 1, 0);
    let mut t = T::new(Some(1));
    t.bed((0, 1, 0));
    let v = t.villager([0.5, 1.0, 0.5], None);
    let i = t.idx(v);
    assert!(t.sim.start_sleeping(i, head));
    t.put((0, 1, 1), "blue_bed[facing=north,part=foot,occupied=true]");
    assert!(t.sim.use_block(head, Dir::North));
    assert!(t.sim.is_sleeping(i));
}

/// `Villager.thunderHit`: off peaceful, a struck villager becomes a witch that stays for good and
/// may join raids, and its bed is free again (`releaseAllPois`).
#[test]
fn lightning_turns_a_villager_into_a_witch() {
    let mut t = T::new(Some(1));
    let v = t.villager([0.5, 1.0, 0.5], None);
    let bed = Pos::new(5, 1, 5);
    t.bed((5, 1, 5));
    assert_eq!(t.sim.poi_take(|k| k == PoiType::Home, |_, _, _| true, bed, 2), Some(bed));
    let i = t.idx(v);
    t.sim.brain_mut(i).set(Memory::Home, MemoryValue::Pos(bed));
    assert_eq!(t.sim.poi_free_tickets(bed), 0);
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert_eq!((t.count("minecraft:villager"), t.count("minecraft:witch")), (0, 1));
    assert_eq!(t.sim.poi_free_tickets(bed), 1);
    let witch = |e: &&rdk_sim::Entity| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:witch");
    let w = t.sim.entities().iter().find(witch).unwrap().uid;
    assert!(t.sim.mob_by_id(w).unwrap().persistent);
    assert!(t.sim.raider_by_id(w).unwrap().can_join_raid);
}

/// `VillagerGoalPackages.getCorePackage` puts `LookAtTargetSink` at priority 0, so it runs
/// before `MoveToTargetSink` at 1.
#[test]
fn a_villager_looks_before_it_walks() {
    let mut t = T::new(Some(3));
    t.sim.set_clock(1000);
    let v = t.villager([0.5, 1.0, 0.5], None);
    let order = (0..100).find_map(|_| {
        let i = t.idx(v);
        let walk = WalkTarget::to_point([8.5, 1.0, 0.5], 0.5, 1);
        t.sim.brain_mut(i).set(Memory::LookTarget, MemoryValue::Look(walk.target.clone()));
        t.sim.brain_mut(i).set(Memory::WalkTarget, MemoryValue::Walk(walk));
        t.sim.run(1);
        let running = t.brain(v).running();
        let at = |name| running.iter().position(|&n| n == name);
        Some((at("LookAtTargetSink")?, at("MoveToTargetSink")?))
    });
    let (look, walk) = order.expect("it looks and walks at once");
    assert!(look < walk);
}

/// `Villager.resetNumberOfRestocks` on a new day: `catchUpDemand` fills the offers up and
/// lowers their demand by `maxUses` for each of the two restocks the day before missed.
#[test]
fn a_new_day_catches_up_a_villagers_demand() {
    let mut t = T::new(Some(11));
    t.sim.set_clock(48000);
    let v = t.villager([0.5, 1.0, 0.5], None);
    let i = t.idx(v);
    t.sim.villager_set_profession(i, Profession::Farmer);
    let max = t.sim.villager_offers(i)[0].max_uses;
    let e = t.sim.villager_ext_mut(i);
    e.last_restock_check_day = 1;
    e.restocks_today = 1;
    e.offers.as_mut().unwrap()[0].uses = 5;
    // Full again, it needs no restock.
    assert!(!t.sim.villager_should_restock(i));
    let e = t.ext(v);
    let o = &e.offers.as_ref().unwrap()[0];
    assert_eq!((o.uses, o.demand, e.restocks_today), (0, -max, 0));
}

/// `Villager.tellWitnessesThatIWasMurdered` asks `NearestVisibleLivingEntities.findAll`, which
/// tests the line of sight: a villager behind a wall hears nothing.
#[test]
fn only_villagers_that_see_a_murder_remember_it() {
    let mut t = T::new(Some(5));
    // Two pens, one block wide, with a wall between them.
    for x in -2..=2 {
        for z in -2..=4 {
            for y in 1..=3 {
                if !(x == -1 && (0..=2).contains(&z) || x == 1 && z == 0) {
                    t.put((x, y, z), "stone");
                }
            }
        }
    }
    let victim = t.villager([-0.5, 1.0, 0.5], None);
    let witness = t.villager([-0.5, 1.0, 2.5], None);
    let hidden = t.villager([1.5, 1.0, 0.5], None);
    let murderer = t.sim.summon_mob("cow", [8.5, 1.0, 8.5], &MobOptions::default()).expect("a cow");
    t.sim.run(45);
    t.sim.damage_entity_by(victim, "minecraft:mob_attack", 100.0, murderer);
    let (w, h) = (t.idx(witness), t.idx(hidden));
    assert_eq!(t.sim.villager_reputation(w, murderer), -125);
    assert_eq!(t.sim.villager_reputation(h, murderer), 0);
}
