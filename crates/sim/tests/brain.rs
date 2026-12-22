//! Brains: memories, sensors, activities and behaviors, and the armadillo that runs on one.
//! Expected draws and timings are worked out from the game's Java (named in each test), not
//! recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::brain::{Activity, Brain, Memory, MemoryValue};
use rdk_sim::mob::kinds::{ArmadilloExt, ArmadilloState};
use rdk_sim::{LegacyRandom, MobOptions, PlayerOptions, Rules, Sim};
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
    /// A sim on the instance's difficulty with no random ticks, and a stone floor with grass on
    /// top from -16 to 16 at y 0; seeded with `seed`, or left with the generators `Sim::new`
    /// makes (entity seeds from `new LegacyRandom(1)`) for `None`.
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

    fn summon(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn state(&self, uid: u64) -> ArmadilloState {
        self.sim.mob_ext::<ArmadilloExt>(self.idx(uid)).expect("an armadillo").state
    }

    fn brain(&self, uid: u64) -> &Brain {
        self.sim.brain(self.idx(uid))
    }
}

/// `MemorySlot.tick` (run by `Brain.forgetOutdatedMemories`): a value set with a time to live of
/// 3 counts down to 0 over three ticks and is still there; the fourth tick finds it expired
/// (`timeToLive <= 0`) and clears it, leaving the time to live at `NEVER_EXPIRE`. Set during a
/// tick (as behaviors and `actuallyHurt` set them), it is gone at the start of the TTL + 1st
/// tick after. A value set with no expiry stays.
#[test]
fn a_memory_with_a_time_to_live_expires() {
    let mut b = Brain::new();
    b.register(Memory::DangerDetectedRecently);
    b.register(Memory::IsPanicking);
    b.set_with_expiry(Memory::DangerDetectedRecently, MemoryValue::Bool(true), 3);
    b.set(Memory::IsPanicking, MemoryValue::Bool(true));
    for left in [2, 1, 0] {
        b.forget_outdated_memories();
        assert!(b.has_memory(Memory::DangerDetectedRecently));
        assert_eq!(b.time_until_expiry(Memory::DangerDetectedRecently), left);
    }
    b.forget_outdated_memories();
    assert!(!b.has_memory(Memory::DangerDetectedRecently));
    assert_eq!(b.time_until_expiry(Memory::DangerDetectedRecently), i64::MAX);
    assert!(b.has_memory(Memory::IsPanicking));
    // `setMemoryInternal`: an unregistered memory is not kept, and `checkMemory` is false for it
    // whatever the status asked.
    b.set(Memory::BreedTarget, MemoryValue::Entity(1));
    assert!(!b.has_memory(Memory::BreedTarget));
    assert!(!b.check(Memory::BreedTarget, rdk_sim::mob::brain::MemoryStatus::ValueAbsent));
    // `isEmptyCollection`: an empty list clears the memory.
    b.register(Memory::NearestLivingEntities);
    b.set(Memory::NearestLivingEntities, MemoryValue::Entities(vec![]));
    assert!(!b.has_memory(Memory::NearestLivingEntities));
}

/// `/summon` makes the armadillo: `Entity`'s generator (seeded from the unique seeds, then
/// `createInsecureUUID`'s two `nextLong`s), `LivingEntity`'s yaw (`nextFloat`), then
/// `Armadillo.makeBrain`: the `Brain` constructor makes the sensors in order, each drawing
/// `randomlyDelayStart`'s `nextInt(scanRate)` from the armadillo's generator: 20 for
/// `NEAREST_LIVING_ENTITIES`, `HURT_BY`, `FOOD_TEMPTATIONS` and `NEAREST_ADULT`, 5 for
/// `ARMADILLO_SCARE_DETECTED`. Then the constructor's `pickNextScuteDropTime`:
/// `nextInt(6000) + 6000`. `finalizeSpawn` draws only from the level's generator.
#[test]
fn an_armadillo_draws_its_sensor_delays_when_made() {
    let mut t = T::new(None);
    let uid = t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    let mut seeds = LegacyRandom::new(1);
    let mut r = LegacyRandom::new(seeds.next_long());
    r.next_long();
    r.next_long();
    r.next_float();
    let delays: Vec<i64> = [20, 20, 20, 20, 5].iter().map(|&n| r.next_int(n) as i64).collect();
    let scute = r.next_int(6000) + 6000;
    let timers = t.brain(uid).sensor_timers();
    let names: Vec<&str> = timers.iter().map(|s| s.0).collect();
    assert_eq!(
        names,
        ["NearestLivingEntitySensor", "HurtBySensor", "TemptingSensor", "AdultSensor", "ArmadilloScareDetected"]
    );
    assert_eq!(timers.iter().map(|s| s.1).collect::<Vec<_>>(), [20, 20, 20, 20, 5]);
    assert_eq!(timers.iter().map(|s| s.2).collect::<Vec<_>>(), delays);
    assert_eq!(t.sim.mob_ext::<ArmadilloExt>(t.idx(uid)).unwrap().scute_time, scute);
    assert_eq!(t.sim.entity_random(uid).unwrap().next_long(), r.next_long());
    // The `Brain` constructor ends with `useDefaultActivity`: core and idle.
    assert!(t.brain(uid).is_active(Activity::Core));
    assert_eq!(t.brain(uid).active_non_core_activity(), Some(Activity::Idle));
}

/// `Armadillo` does not override `finalizeSpawn`; `AgeableMob.finalizeSpawn` with no group data
/// draws nothing, and `Mob.finalizeSpawn` draws `triangle(0, 0.11485)` (two `nextDouble`s) for
/// the follow range and `nextFloat() < 0.05F` for the left hand from the level's generator.
#[test]
fn summoning_an_armadillo_draws_from_the_level() {
    let mut t = T::new(Some(1));
    t.sim.seed_level_random(42);
    let mut r = LegacyRandom::new(42);
    t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
}

/// `Armadillo.actuallyHurt`: hurt by a living entity, it remembers `DANGER_DETECTED_RECENTLY`
/// for 80 ticks and `rollUp`s at once (`ROLLING`). `ArmadilloAi.updateActivity` then makes
/// `PANIC` active, where `ArmadilloBallUp` starts (on the ground) and turns it `SCARED` once it
/// has been rolling more than 10 ticks. The player who hurt it is `getLastHurtByMob` for 100
/// ticks, which `isScaredBy` counts, so the scare sensor keeps the danger fresh; after that
/// the danger runs out, it starts `UNROLLING` below 30 ticks left, and when the memory is gone
/// `ARMADILLO_ROLLING_OUT` rolls it out (`IDLE`).
#[test]
fn a_hurt_armadillo_rolls_up_and_later_unrolls() {
    let mut t = T::new(Some(1));
    let arm = t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    let player = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(5);
    assert_eq!(t.state(arm), ArmadilloState::Idle);
    assert!(t.sim.damage_entity_by(arm, "minecraft:player_attack", 1.0, player));
    assert_eq!(t.state(arm), ArmadilloState::Rolling);
    assert_eq!(t.brain(arm).time_until_expiry(Memory::DangerDetectedRecently), 80);
    let mut seen = vec![ArmadilloState::Rolling];
    let mut panic_active = false;
    for _ in 0..400 {
        t.sim.run(1);
        let s = t.state(arm);
        if seen.last() != Some(&s) {
            seen.push(s);
        }
        panic_active |= t.brain(arm).active_non_core_activity() == Some(Activity::Panic);
    }
    assert!(panic_active);
    assert_eq!(
        seen,
        [ArmadilloState::Rolling, ArmadilloState::Scared, ArmadilloState::Unrolling, ArmadilloState::Idle]
    );
    assert!(!t.brain(arm).has_memory(Memory::DangerDetectedRecently));
    assert_eq!(t.brain(arm).active_non_core_activity(), Some(Activity::Idle));
}

/// `Armadillo.hurtServer`: a scared armadillo takes `(damage - 1) / 2`. A zombie (`#undead`)
/// that hits it keeps it scared while it stays within 7 blocks (`isScaredBy`); once the zombie
/// is dead (no longer alive, so the living entity sensor drops it) the danger runs out and the
/// armadillo unrolls.
#[test]
fn an_armadillo_hit_by_a_zombie_stays_rolled_up_while_it_is_near() {
    let mut t = T::new(Some(1));
    let arm = t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    let zombie = t.summon("zombie", [2.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.run(5);
    let (a, z) = (t.idx(arm), t.idx(zombie));
    assert!(t.sim.mob_do_hurt_target(z, a));
    assert_eq!(t.state(arm), ArmadilloState::Rolling);
    t.sim.run(300);
    assert_eq!(t.state(arm), ArmadilloState::Scared);
    let health = t.sim.living_by_id(arm).unwrap().health;
    // Past the hurt cooldown, a hit of 5 takes (5 - 1) / 2 = 2.
    assert!(t.sim.damage_entity(arm, "generic", 5.0));
    assert_eq!(t.sim.living_by_id(arm).unwrap().health, health - 2.0);
    assert!(t.sim.damage_entity(zombie, "generic_kill", 1000.0));
    t.sim.run(300);
    assert_eq!(t.state(arm), ArmadilloState::Idle);
}

/// `ArmadilloAi.ArmadilloPanic`: hurt by a type in `#panic_environmental_causes` (here
/// `cactus`), `HurtBySensor` remembers it at its next scan, and the armadillo panics:
/// `IS_PANICKING`, running to places `LandRandomPos.getPos(mob, 5, 4)` picks at twice its speed.
/// It does not roll up (`actuallyHurt` with no living attacker rolls out instead).
#[test]
fn an_armadillo_panics_from_a_cactus() {
    let mut t = T::new(Some(1));
    let arm = t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(5);
    let start = t.pos(arm);
    assert!(t.sim.damage_entity(arm, "cactus", 1.0));
    let mut panicked = false;
    for _ in 0..25 {
        t.sim.run(1);
        panicked |= t.sim.is_panicking(t.idx(arm));
    }
    assert!(panicked);
    assert_eq!(t.state(arm), ArmadilloState::Idle);
    t.sim.run(40);
    let p = t.pos(arm);
    let d = ((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt();
    assert!(d > 1.5, "the armadillo did not run: {d}");
}

/// Left alone, an armadillo looks about and strolls (`RunOne` of `RandomStroll.stroll`,
/// `SetWalkTargetFromLookTarget` and `DoNothing`, then `MoveToTargetSink`).
#[test]
fn an_armadillo_wanders() {
    let mut t = T::new(Some(1));
    let arm = t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    let start = t.pos(arm);
    let mut moved = 0.0f64;
    let mut walked = false;
    for _ in 0..2400 {
        t.sim.run(1);
        let p = t.pos(arm);
        moved = moved.max(((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt());
        walked |= t.brain(arm).running().contains(&"MoveToTargetSink");
    }
    assert!(walked);
    assert!(moved > 2.0, "the armadillo stood still: {moved}");
    assert_eq!(t.state(arm), ArmadilloState::Idle);
}

/// `TemptingSensor` (`FOOD_TEMPTATIONS`, `#armadillo_food`) and `FollowTemptation`: an armadillo
/// follows a player holding a spider eye to within 2 blocks (`closeEnoughDistance` for an
/// adult), unless its `RunOne` picks `BabyFollowAdult`, which does nothing for an adult.
#[test]
fn an_armadillo_follows_a_spider_eye() {
    let mut t = T::new(Some(1));
    let arm = t.summon("armadillo", [0.5, 1.0, 0.5], MobOptions::default());
    let eye = rdk_sim::world::Stack { item: "minecraft:spider_eye".into(), count: 1, max: 64, components: None };
    t.sim.add_player([7.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(eye), ..Default::default() });
    t.sim.run(400);
    let p = t.pos(arm);
    let d = ((p[0] - 7.5).powi(2) + (p[2] - 0.5).powi(2)).sqrt();
    assert!(d < 3.5, "the armadillo is {d} from the player");
}

/// `Sensor.updateTargetingConditionRanges` sets one range for the sensors of every mob, which stays
/// when the mob that set it is gone. A warden's follow range is 24 (`Warden.createAttributes`).
#[test]
fn the_sensors_range_outlives_the_mob_that_set_it() {
    let mut t = T::new(Some(1));
    assert_eq!(t.sim.sensor_targeting_range(), 16.0);
    let warden = t.summon("minecraft:warden", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(25);
    // Spawning adds a random part to the attribute.
    let range = t.sim.sensor_targeting_range();
    assert!(range > 20.0, "{range}");
    assert!(t.sim.damage_entity(warden, "minecraft:generic_kill", f32::MAX));
    t.sim.run(25);
    assert_eq!(t.sim.entity_index(warden), None);
    assert_eq!(t.sim.sensor_targeting_range(), range);
}
