use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::equipment::DifficultyInstance;
use rdk_sim::mob::kinds::{SkeletonExt, ZombieExt};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot, SpawnReason};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

fn data_on(difficulty: &str) -> Arc<GameData> {
    let mut d = GameData::from_json(json()).unwrap();
    d.settings.difficulty = difficulty.into();
    Arc::new(d)
}

struct T {
    sim: Sim,
}

impl T {
    fn new() -> T {
        T::with_data(data())
    }

    fn hard() -> T {
        let mut d = GameData::from_json(json()).unwrap();
        d.settings.difficulty = "hard".into();
        // The instance has these off, and `Zombie.hurtServer` needs `isSpawningMonsters`.
        d.settings.game_rules.insert("spawn_mobs".into(), "true".into());
        d.settings.game_rules.insert("spawn_monsters".into(), "true".into());
        T::with_data(Arc::new(d))
    }

    fn with_data(data: Arc<GameData>) -> T {
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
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

    /// Like `EntityType.create`, without `finalizeSpawn`.
    fn create(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.summon(id, at, MobOptions { reason: None, ..Default::default() })
    }

    fn index(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some()
    }

    fn held(&self, uid: u64, slot: Slot) -> Option<String> {
        self.sim.living_by_id(uid).unwrap().item(slot).map(|s| s.item.clone())
    }

    fn of_type(&self, id: &str) -> Vec<u64> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == id))
            .map(|e| e.uid)
            .collect()
    }

    fn items(&self) -> Vec<String> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if e.alive => Some(stack.item.clone()),
                _ => None,
            })
            .collect()
    }

    fn zombie_ext(&self, uid: u64) -> ZombieExt {
        self.sim.mob_ext::<ZombieExt>(self.index(uid)).unwrap().clone()
    }

    fn notes_say(&self, what: &str) -> bool {
        self.sim.notes().iter().any(|n| n.what.contains(what))
    }
}

fn stack(item: &str) -> Stack {
    Stack { item: item.into(), count: 1, max: 1, components: None }
}

/// `DifficultyInstance.calculateDifficulty` scales the difficulty by 0.75, plus up to 0.25 between
/// 72000 and 1512000 ticks, plus the moon's quarter, which that part caps. `getSpecialMultiplier`
/// maps 2..4 onto 0..1.
#[test]
fn the_regional_difficulty_follows_the_clock_and_the_moon() {
    // Easy at the start: 1 * 0.75.
    let d = DifficultyInstance::new(1, 0, 0, 1.0);
    assert_eq!(d.effective, 0.75);
    assert_eq!(d.special_multiplier(), 0.0);
    // Hard, a fully grown world and a full moon: 3 * (0.75 + 0.25 + 0.25) = 3.75.
    let d = DifficultyInstance::new(3, 1536000, 0, 1.0);
    assert_eq!(d.effective, 3.75);
    assert_eq!(d.special_multiplier(), 0.875);
    // At 72000 + 144000 ticks the clock gives 0.025, which caps the full moon's 0.25.
    let d = DifficultyInstance::new(3, 72000 + 144000, 0, 1.0);
    assert!((d.effective - 3.0 * (0.75 + 0.025 + 0.025)).abs() < 1e-5);
    // `ServerLevel.getCurrentDifficultyAt`: the phase is (clock / 24000) % 8, and 0 is the full
    // moon.
    let mut t = T::hard();
    t.sim.set_clock(1536000);
    assert_eq!(t.sim.current_difficulty_at(Pos::new(0, 1, 0)).effective, 3.75);
    t.sim.set_clock(1536000 + 4 * 24000);
    // The new moon: 3 * (0.75 + 0.25) = 3.0.
    assert_eq!(t.sim.current_difficulty_at(Pos::new(0, 1, 0)).effective, 3.0);
}

/// `Zombie.finalizeSpawn` on easy at the start, where the special multiplier is 0.
/// `handleAttributes` then draws from the zombie's own generator: reinforcement chance, knockback
/// resistance, follow range and leader.
#[test]
fn a_spawned_zombie_draws_from_the_level_then_from_itself() {
    let mut t = T::new();
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    t.sim.seed_level_random(42);
    let mut level = LegacyRandom::new(42);
    let mut own = t.sim.entity_random(z).unwrap();
    let i = t.index(z);
    t.sim.zombie_finalize_spawn(i, SpawnReason::Command, None);
    level.triangle(0.0, 0.11485000000000001);
    level.next_float();
    assert!(level.next_float() >= 0.0); // loot: never under 0
    let baby = level.next_float() < 0.05;
    if baby && (level.next_float() as f64) >= 0.05 {
        level.next_float();
    }
    level.next_float(); // doors
    level.next_float(); // armour
    let weapon = level.next_float() < 0.01;
    if weapon {
        level.next_int(6);
        level.next_float();
    }
    assert_eq!(t.sim.level_random().next_long(), level.next_long());
    let chance = own.next_double() * 0.1f32 as f64;
    let kb = own.next_double() * 0.05f32 as f64;
    own.next_double();
    own.next_float();
    let l = t.sim.living_by_id(z).unwrap();
    assert_eq!(l.attributes.base("minecraft:spawn_reinforcements"), chance);
    assert_eq!(l.attributes.value("minecraft:knockback_resistance"), kb);
    assert_eq!(t.sim.entity_random(z).unwrap().next_long(), own.next_long());
    assert_eq!(t.sim.mob_by_id(z).unwrap().flag_baby, baby);
    assert!(!t.zombie_ext(z).can_break_doors);
}

/// With a special multiplier of 0.875, `nextFloat() < 0.04375` makes a leader.
/// `Mob.finalizeSpawn` draws the follow range bonus only for a mob without one.
#[test]
fn a_second_finalize_draws_no_follow_range() {
    let mut t = T::new();
    let z = t.create("creeper", [0.5, 1.0, 0.5]);
    let i = t.index(z);
    t.sim.mob_finalize_spawn(i, SpawnReason::Command);
    t.sim.seed_level_random(42);
    t.sim.mob_finalize_spawn(i, SpawnReason::Command);
    let mut level = LegacyRandom::new(42);
    level.next_float();
    assert_eq!(t.sim.level_random().next_long(), level.next_long());
}

/// `leader_zombie_bonus` is `nextDouble() * 0.25 + 0.5` for the reinforcement chance, and
/// `nextDouble() * 3 + 1`, multiplied, for the maximum health.
#[test]
fn a_zombie_leader_breaks_doors() {
    let mut t = T::hard();
    t.sim.set_clock(1536000);
    // Spawns until one is a leader.
    let mut found = false;
    for k in 0..400 {
        let z = t.create("zombie", [0.5, 1.0, 0.5 + (k % 10) as f64]);
        let mut own = t.sim.entity_random(z).unwrap();
        let i = t.index(z);
        t.sim.zombie_finalize_spawn(i, SpawnReason::Command, None);
        own.next_double();
        own.next_double();
        own.next_double();
        if own.next_float() < 0.875 * 0.05 {
            let r = own.next_double() * 0.25 + 0.5;
            let h = own.next_double() * 3.0 + 1.0;
            let l = t.sim.living_by_id(z).unwrap();
            let m = l.attributes.modifier("minecraft:spawn_reinforcements", "minecraft:leader_zombie_bonus").unwrap();
            assert_eq!(m.amount, r);
            assert_eq!(l.attributes.value("minecraft:max_health"), 20.0 * (1.0 + h));
            assert_eq!(l.health, l.max_health());
            assert!(t.zombie_ext(z).can_break_doors);
            assert!(t.sim.mob_by_id(z).unwrap().goals.goals.iter().any(|g| g.goal.name() == "BreakDoorGoal" && g.priority == 1));
            found = true;
            break;
        }
        t.sim.damage_entity(z, "generic_kill", 1.0e9);
    }
    assert!(found, "no leader in 400 spawns");
}

/// `Zombie.registerGoals` and `addBehaviourGoals`.
#[test]
fn a_zombie_has_the_zombie_goals() {
    let mut t = T::new();
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    let m = t.sim.mob_by_id(z).unwrap();
    let goals: Vec<(i32, &str)> = m.goals.goals.iter().map(|g| (g.priority, g.goal.name())).collect();
    assert_eq!(
        goals,
        vec![
            (4, "ZombieAttackTurtleEggGoal"),
            (8, "LookAtPlayerGoal"),
            (8, "RandomLookAroundGoal"),
            (2, "SpearUseGoal"),
            (3, "ZombieAttackGoal"),
            (6, "MoveThroughVillageGoal"),
            (7, "WaterAvoidingRandomStrollGoal"),
        ]
    );
    assert_eq!(m.targets.goals.len(), 5);
    assert!(!t.notes_say("own AI is not copied"));
}

/// `Mob.burnUndead` wears down a helmet by `hurtAndBreak(nextInt(2))` instead. A husk is not in
/// `#burn_in_daylight`.
#[test]
fn zombies_burn_in_daylight_unless_helmeted_and_husks_never() {
    let mut t = T::new();
    t.sim.set_clock(6000);
    let bare = t.create("zombie", [0.5, 1.0, 0.5]);
    let opts = MobOptions {
        reason: None,
        living: LivingOptions { equipment: vec![(Slot::Head, stack("minecraft:iron_helmet"))], ..Default::default() },
        ..Default::default()
    };
    let helmeted = t.summon("zombie", [4.5, 1.0, 0.5], opts);
    let husk = t.create("husk", [-4.5, 1.0, 0.5]);
    let mut burned = false;
    for _ in 0..300 {
        t.sim.run(1);
        burned |= t.sim.entity_fire(bare) > 0;
        assert_eq!(t.sim.entity_fire(helmeted), 0);
        assert_eq!(t.sim.entity_fire(husk), 0);
    }
    assert!(burned);
    let helmet = t.sim.living_by_id(helmeted).unwrap().item(Slot::Head).cloned().unwrap();
    assert!(rdk_sim::mob::equipment::damage_value(&helmet) > 0, "the helmet was not worn: {helmet:?}");
}

/// The drowning `ConversionTracker` counts 600 ticks and converts after 300 more.
/// `ConversionParams.single(this, true, true)` keeps the equipment and the drop chances.
#[test]
fn a_zombie_under_water_becomes_a_drowned() {
    let mut t = T::new();
    for x in -2..=2 {
        for z in -2..=2 {
            for y in -3..=3 {
                t.put((x, y, z), if x.abs() == 2 || z.abs() == 2 || y == -3 { "stone" } else { "water[level=0]" });
            }
        }
    }
    let opts = MobOptions {
        reason: None,
        living: LivingOptions { equipment: vec![(Slot::MainHand, stack("minecraft:iron_sword"))], ..Default::default() },
        ..Default::default()
    };
    let z = t.summon("zombie", [0.5, -2.0, 0.5], opts);
    t.sim.run(20);
    assert!(t.zombie_ext(z).drowning.affliction_time > 0);
    assert!(!t.zombie_ext(z).drowning.converting);
    t.sim.run(600);
    assert!(t.zombie_ext(z).drowning.converting);
    t.sim.run(320);
    assert!(!t.alive(z));
    let drowned = t.of_type("minecraft:drowned");
    assert_eq!(drowned.len(), 1);
    assert_eq!(t.held(drowned[0], Slot::MainHand).as_deref(), Some("minecraft:iron_sword"));
}

/// `Husk.convertsToWhenDrowning` is a zombie.
#[test]
fn a_husk_under_water_becomes_a_zombie() {
    let mut t = T::new();
    for x in -2..=2 {
        for z in -2..=2 {
            for y in -3..=3 {
                t.put((x, y, z), if x.abs() == 2 || z.abs() == 2 || y == -3 { "stone" } else { "water[level=0]" });
            }
        }
    }
    let h = t.create("husk", [0.5, -2.0, 0.5]);
    t.sim.run(940);
    assert!(!t.alive(h));
    assert_eq!(t.of_type("minecraft:zombie").len(), 1);
}

/// `Zombie.killedEntity` always calls `convertVillagerToZombieVillager` on hard.
#[test]
fn a_villager_killed_by_a_zombie_on_hard_turns() {
    let mut t = T::hard();
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    let v = t.create("villager", [3.5, 1.0, 0.5]);
    assert!(t.sim.damage_entity_by(v, "minecraft:mob_attack", 1000.0, z));
    assert!(!t.alive(v));
    let zv = t.of_type("minecraft:zombie_villager");
    assert_eq!(zv.len(), 1);
    assert!(t.zombie_ext(zv[0]).villager_data_finalized);
}

/// The villager turns only if the zombie's `nextBoolean()` is false.
#[test]
fn on_normal_a_villager_turns_on_a_coin_flip() {
    let mut t = T::with_data(data_on("normal"));
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    let v = t.create("villager", [3.5, 1.0, 0.5]);
    let mut own = t.sim.entity_random(z).unwrap();
    t.sim.damage_entity_by(v, "minecraft:mob_attack", 1000.0, z);
    let turned = !own.next_bool();
    assert_eq!(t.of_type("minecraft:zombie_villager").len(), turned as usize);
}

/// `ZombieVillager.mobInteract` calls `startConverting` with `random.nextInt(2401) + 3600` ticks,
/// and gives strength for that long at amplifier `min(difficulty - 1, 0)`.
#[test]
fn curing_a_zombie_villager() {
    let mut t = T::new();
    let opts = MobOptions {
        reason: None,
        living: LivingOptions { effects: vec![("minecraft:weakness".into(), 2000, 0)], ..Default::default() },
        ..Default::default()
    };
    let zv = t.summon("zombie_villager", [0.5, 1.0, 0.5], opts);
    let none = t.create("zombie_villager", [4.5, 1.0, 0.5]);
    assert!(!t.sim.cure_zombie_villager(none, None), "no weakness, no cure");
    let mut own = t.sim.entity_random(zv).unwrap();
    assert!(t.sim.cure_zombie_villager(zv, None));
    let time = own.next_int(2401) + 3600;
    let e = t.zombie_ext(zv);
    assert!(e.villager_converting);
    assert_eq!(e.villager_conversion_time, time);
    let l = t.sim.living_by_id(zv).unwrap();
    assert!(!l.has_effect("minecraft:weakness"));
    let strength = l.effect("minecraft:strength").unwrap();
    assert_eq!((strength.duration, strength.amplifier), (time, 0));
    let i = t.index(zv);
    t.sim.mob_ext_mut::<ZombieExt>(i).unwrap().villager_conversion_time = 3;
    t.sim.run(3);
    assert!(!t.alive(zv));
    let v = t.of_type("minecraft:villager");
    assert_eq!(v.len(), 1);
    assert!(t.sim.living_by_id(v[0]).unwrap().has_effect("minecraft:nausea"));
}

/// `ZombieVillager.defineSynchedData` draws the profession before the constructor of `LivingEntity`
/// draws the yaw.
#[test]
fn a_zombie_villager_draws_its_profession_first() {
    let mut t = T::new();
    let zv = t.create("zombie_villager", [2.5, 1.0, 0.5]);
    let e = t.zombie_ext(zv);
    assert_eq!(e.villager_data.level, 1);
    assert_eq!(e.villager_conversion_time, -1);
}

/// `ZombifiedPiglin.populateDefaultEquipmentSlots` draws `nextInt(20) == 0` for a spear, and
/// nothing for armour. `randomizeReinforcementsChance` is 0 without a draw.
#[test]
fn a_zombified_piglin_spawns_with_gold() {
    let mut t = T::new();
    let z = t.create("zombified_piglin", [0.5, 1.0, 0.5]);
    t.sim.seed_level_random(7);
    let mut level = LegacyRandom::new(7);
    let mut own = t.sim.entity_random(z).unwrap();
    let i = t.index(z);
    t.sim.zombie_finalize_spawn(i, SpawnReason::Command, None);
    level.triangle(0.0, 0.11485000000000001);
    level.next_float();
    level.next_float();
    let baby = level.next_float() < 0.05;
    if baby && (level.next_float() as f64) >= 0.05 {
        level.next_float();
    }
    level.next_float();
    let spear = level.next_int(20) == 0;
    level.next_float(); // the weapon enchantment
    assert_eq!(t.sim.level_random().next_long(), level.next_long());
    let item = if spear { "minecraft:golden_spear" } else { "minecraft:golden_sword" };
    assert_eq!(t.held(z, Slot::MainHand).as_deref(), Some(item));
    assert_eq!(t.sim.living_by_id(z).unwrap().attributes.base("minecraft:spawn_reinforcements"), 0.0);
    own.next_double();
    own.next_double();
    own.next_float();
    assert_eq!(t.sim.entity_random(z).unwrap().next_long(), own.next_long());
}

/// `HurtByTargetGoal` with `setAlertOthers()`. `setTarget` draws the delay of the first anger sound
/// (0 to 20) and the alert interval (80 to 120).
#[test]
fn hurting_a_zombified_piglin_angers_its_friends() {
    let mut t = T::new();
    let a = t.create("zombified_piglin", [0.5, 1.0, 0.5]);
    let b = t.create("zombified_piglin", [3.5, 1.0, 0.5]);
    let p = t.sim.add_player([8.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(2);
    assert_eq!(t.sim.mob_by_id(a).unwrap().target, None);
    assert!(t.sim.damage_entity_by(a, "minecraft:player_attack", 1.0, p));
    t.sim.run(2);
    assert_eq!(t.sim.mob_by_id(a).unwrap().target, Some(p));
    assert_eq!(t.sim.mob_by_id(b).unwrap().target, Some(p));
    let e = t.zombie_ext(b);
    assert!(e.ticks_until_next_alert <= 120);
    assert!(e.play_first_anger_sound_in <= 20);
}

/// `Drowned.populateDefaultEquipmentSlots` draws `nextFloat() > 0.9` and then `nextInt(16) < 10`
/// for a trident, and nothing for armour. An empty off hand then draws `nextFloat() < 0.03F` for a
/// nautilus shell.
#[test]
fn a_spawned_drowned_draws_for_its_trident_and_shell() {
    let mut t = T::new();
    let d = t.create("drowned", [0.5, 1.0, 0.5]);
    t.sim.seed_level_random(3);
    let mut level = LegacyRandom::new(3);
    let i = t.index(d);
    t.sim.zombie_finalize_spawn(i, SpawnReason::Command, None);
    level.triangle(0.0, 0.11485000000000001);
    level.next_float();
    level.next_float();
    let baby = level.next_float() < 0.05;
    if baby && (level.next_float() as f64) >= 0.05 {
        level.next_float();
    }
    level.next_float();
    let mut item = None;
    if (level.next_float() as f64) > 0.9 {
        item = Some(if level.next_int(16) < 10 { "minecraft:trident" } else { "minecraft:fishing_rod" });
        level.next_float();
    }
    let shell = level.next_float() < 0.03;
    assert_eq!(t.sim.level_random().next_long(), level.next_long());
    assert_eq!(t.held(d, Slot::MainHand).as_deref(), item);
    assert_eq!(t.held(d, Slot::OffHand).is_some(), shell);
}

/// `DrownedTridentAttackGoal` is a `RangedAttackGoal(1.0, 40, 10)`, and the trident may not be
/// picked up.
#[test]
fn a_drowned_throws_its_trident() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let opts = MobOptions {
        reason: None,
        living: LivingOptions { equipment: vec![(Slot::MainHand, stack("minecraft:trident"))], ..Default::default() },
        ..Default::default()
    };
    let d = t.summon("drowned", [0.5, 1.0, 0.5], opts);
    t.sim.add_player([7.5, 1.0, 0.5], &PlayerOptions::default());
    let mut thrown = false;
    for _ in 0..200 {
        t.sim.run(1);
        thrown |= t.sim.entities().iter().any(|e| matches!(&e.kind, EntityKind::Arrow { trident: Some(_), pickup, .. } if *pickup == rdk_sim::Pickup::Disallowed));
        if thrown {
            break;
        }
    }
    assert!(thrown);
    // The drowned keeps its own trident.
    assert_eq!(t.held(d, Slot::MainHand).as_deref(), Some("minecraft:trident"));
}

/// `AbstractSkeleton.finalizeSpawn` draws for armour, the enchantment of the weapon and loot after
/// `Mob.finalizeSpawn`. `onEquipItem` changes the melee goal to the bow goal.
#[test]
fn a_spawned_skeleton_gets_a_bow() {
    let mut t = T::new();
    let s = t.create("skeleton", [0.5, 1.0, 0.5]);
    assert!(t.sim.mob_by_id(s).unwrap().goals.goals.iter().any(|g| g.goal.name() == "MeleeAttackGoal" && g.priority == 4));
    t.sim.seed_level_random(9);
    let mut level = LegacyRandom::new(9);
    let i = t.index(s);
    let kind = t.sim.mob_kind(i);
    kind.finalize_spawn(&mut t.sim, i, SpawnReason::Command);
    level.triangle(0.0, 0.11485000000000001);
    level.next_float();
    level.next_float();
    level.next_float();
    level.next_float();
    assert_eq!(t.sim.level_random().next_long(), level.next_long());
    assert_eq!(t.held(s, Slot::MainHand).as_deref(), Some("minecraft:bow"));
    let m = t.sim.mob_by_id(s).unwrap();
    assert!(m.goals.goals.iter().any(|g| g.goal.name() == "RangedBowAttackGoal" && g.priority == 4));
    assert!(!m.goals.goals.iter().any(|g| g.goal.name() == "MeleeAttackGoal"));
}

/// The stone sword draws no enchantment.
#[test]
fn a_wither_skeleton_withers_what_it_hits() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    t.sim.seed_level_random(5);
    let w = t.summon("wither_skeleton", [0.5, 1.0, 0.5], MobOptions::default());
    let mut level = LegacyRandom::new(5);
    level.triangle(0.0, 0.11485000000000001);
    level.next_float();
    level.next_float();
    assert_eq!(t.sim.level_random().next_long(), level.next_long());
    assert_eq!(t.held(w, Slot::MainHand).as_deref(), Some("minecraft:stone_sword"));
    assert_eq!(t.sim.living_by_id(w).unwrap().attributes.base("minecraft:attack_damage"), 4.0);
    let p = t.sim.add_player([3.5, 1.0, 0.5], &PlayerOptions::default());
    let mut withered = false;
    for _ in 0..300 {
        t.sim.run(1);
        if t.sim.living_by_id(p).is_some_and(|l| l.has_effect("minecraft:wither")) {
            withered = true;
            break;
        }
    }
    assert!(withered);
    assert!(!t.sim.add_effect(w, "wither", 100, 0));
}

/// A stray tips its arrows with slowness, and a skeleton's arrows may not be picked up.
#[test]
fn skeletons_shoot_and_strays_tip_their_arrows() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let s = t.summon("stray", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.add_player([9.5, 1.0, 0.5], &PlayerOptions::default());
    let mut arrow = None;
    for _ in 0..200 {
        t.sim.run(1);
        arrow = t.sim.entities().iter().find_map(|e| match &e.kind {
            EntityKind::Arrow { trident: None, stack, pickup, .. } => Some((stack.clone(), *pickup)),
            _ => None,
        });
        if arrow.is_some() {
            break;
        }
    }
    let (st, pickup) = arrow.expect("no arrow");
    assert_eq!(pickup, rdk_sim::Pickup::Disallowed);
    assert!(st.components.unwrap().contains("minecraft:slowness"));
    assert!(t.alive(s));
}

/// The freezing `ConversionTracker` counts 140 ticks and converts after 300 more. `canFreeze` is
/// false, so the skeleton takes no damage.
#[test]
fn a_skeleton_in_powder_snow_becomes_a_stray() {
    let mut t = T::new();
    for (x, z) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        for y in 1..=3 {
            t.put((x, y, z), "stone");
        }
    }
    t.put((0, 1, 0), "powder_snow");
    t.put((0, 2, 0), "powder_snow");
    t.put((0, 0, 0), "stone");
    let opts = MobOptions {
        reason: None,
        living: LivingOptions { equipment: vec![(Slot::MainHand, stack("minecraft:bow"))], ..Default::default() },
        ..Default::default()
    };
    let s = t.summon("skeleton", [0.5, 1.0, 0.5], opts);
    t.sim.run(150);
    let i = t.index(s);
    assert!(t.sim.mob_ext::<SkeletonExt>(i).unwrap().freezing.converting);
    assert_eq!(t.sim.living_by_id(s).unwrap().health, 20.0);
    t.sim.run(310);
    assert!(!t.alive(s));
    let strays = t.of_type("minecraft:stray");
    assert_eq!(strays.len(), 1);
    assert_eq!(t.held(strays[0], Slot::MainHand).as_deref(), Some("minecraft:bow"));
    // The bow came by `setItemSlot`, so the stray has the bow goal.
    let m = t.sim.mob_by_id(strays[0]).unwrap();
    assert!(m.goals.goals.iter().any(|g| g.goal.name() == "RangedBowAttackGoal"));
}

/// A mob of type `id` after `ticks` in powder snow, with `worn` on its feet.
fn frozen(id: &str, worn: Option<&str>, ticks: u64) -> (T, u64) {
    let mut t = T::new();
    t.sim.set_clock(18000);
    for (x, z) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        for y in 1..=3 {
            t.put((x, y, z), "stone");
        }
    }
    t.put((0, 1, 0), "powder_snow");
    t.put((0, 2, 0), "powder_snow");
    t.put((0, 0, 0), "stone");
    let mut equipment = vec![(Slot::MainHand, stack("minecraft:iron_sword"))];
    equipment.extend(worn.map(|w| (Slot::Feet, stack(w))));
    let opts = MobOptions { reason: None, living: LivingOptions { equipment, ..Default::default() }, ..Default::default() };
    let z = t.summon(id, [0.5, 1.0, 0.5], opts);
    t.sim.run(ticks);
    (t, z)
}

/// `Zombie.freezingTracker` counts 140 ticks and converts after 300 more, into what
/// `convertsToWhenFreezing` gives.
#[test]
fn zombies_in_powder_snow_freeze_into_others() {
    for (from, to) in [("zombie", "frostbite"), ("husk", "zombie"), ("drowned", "zombie")] {
        let (mut t, z) = frozen(from, None, 135);
        let e = t.zombie_ext(z).freezing;
        assert!(e.affliction_time > 120 && !e.converting, "{from}: {e:?}");
        t.sim.run(15);
        assert!(t.zombie_ext(z).freezing.converting, "{from}");
        t.sim.run(280);
        assert!(t.alive(z), "{from}");
        t.sim.run(20);
        assert!(!t.alive(z), "{from}");
        let got = t.of_type(&format!("minecraft:{to}"));
        assert_eq!(got.len(), 1, "{from}");
        assert_eq!(t.held(got[0], Slot::MainHand).as_deref(), Some("minecraft:iron_sword"));
    }
}

/// `convertsWhenFreezing` is false for the first three, and `isWearingFreezeImmuneWearables()`
/// stops the tracker for the others.
#[test]
fn what_does_not_freeze_into_another() {
    for (id, worn) in [
        ("frostbite", None),
        ("zombie_villager", None),
        ("zombified_piglin", None),
        ("zombie", Some("minecraft:leather_boots")),
        ("skeleton", Some("minecraft:leather_boots")),
    ] {
        let (t, z) = frozen(id, worn, 460);
        assert!(t.alive(z), "{id}");
    }
}

/// `Frostbite.convertsToWhenDrowning` is a zombie.
#[test]
fn a_frostbite_under_water_becomes_a_zombie() {
    let mut t = T::new();
    for x in -2..=2 {
        for z in -2..=2 {
            for y in -3..=3 {
                t.put((x, y, z), if x.abs() == 2 || z.abs() == 2 || y == -3 { "stone" } else { "water[level=0]" });
            }
        }
    }
    let f = t.create("frostbite", [0.5, -2.0, 0.5]);
    t.sim.run(940);
    assert!(!t.alive(f));
    assert_eq!(t.of_type("minecraft:zombie").len(), 1);
}

/// `Frostbite.populateDefaultEquipmentSlots` draws `nextFloat() > 0.75` for an ice ball, and
/// nothing for armour.
#[test]
fn a_spawned_frostbite_draws_for_its_ice_ball() {
    let mut held = [false; 2];
    for seed in 0..12 {
        let mut t = T::new();
        let f = t.create("frostbite", [0.5, 1.0, 0.5]);
        let a = &t.sim.living_by_id(f).unwrap().attributes;
        assert_eq!((a.value("minecraft:max_health"), a.value("minecraft:movement_speed")), (24.0, 0.21f32 as f64));
        t.sim.seed_level_random(seed);
        let mut level = LegacyRandom::new(seed);
        let i = t.index(f);
        t.sim.zombie_finalize_spawn(i, SpawnReason::Command, None);
        level.triangle(0.0, 0.11485000000000001);
        level.next_float();
        level.next_float();
        let baby = level.next_float() < 0.05;
        if baby && (level.next_float() as f64) >= 0.05 {
            level.next_float();
        }
        level.next_float();
        let ball = level.next_float() as f64 > 0.75;
        if ball {
            // `populateDefaultEquipmentEnchantments` for the main hand.
            level.next_float();
        }
        assert_eq!(t.sim.level_random().next_long(), level.next_long(), "{seed}");
        assert_eq!(t.held(f, Slot::MainHand).as_deref(), ball.then_some("minecraft:ice_ball"), "{seed}");
        held[ball as usize] = true;
    }
    assert_eq!(held, [true; 2]);
}

/// `RangedZombie.shouldDoRangedAttack` and `Frostbite.getRangedAttackIntervalMin`: every 60 ticks
/// on easy, and every 15 to 30 on hard.
#[test]
fn a_frostbite_throws_ice_balls_from_afar() {
    let throws = |difficulty: &str, item: Option<&str>| {
        let mut t = T::with_data(data_on(difficulty));
        t.sim.set_clock(18000);
        for x in -1..=9 {
            // The pit keeps the frostbite from coming nearer.
            for z in -16..=16 {
                if (2..=5).contains(&x) {
                    t.put((x, 0, z), "air");
                    t.put((x, -1, z), "air");
                }
            }
        }
        let equipment = item.map(|i| (Slot::MainHand, stack(i))).into_iter().collect();
        let opts = MobOptions { reason: None, living: LivingOptions { equipment, ..Default::default() }, ..Default::default() };
        let f = t.summon("frostbite", [0.5, 1.0, 0.5], opts);
        let p = t.sim.add_player([8.5, 1.0, 0.5], &PlayerOptions::default());
        let (i, j) = (t.index(f), t.index(p));
        t.sim.mob_set_target(i, Some(j));
        let mut seen = std::collections::BTreeSet::new();
        let mut at = Vec::new();
        for tick in 0..200 {
            t.sim.run(1);
            let balls: Vec<u64> = t.sim.entities().iter().filter(|e| t.sim.entity_type(e.uid).as_deref() == Some("minecraft:ice_ball")).map(|e| e.uid).collect();
            for b in balls {
                if seen.insert(b) {
                    at.push(tick);
                }
            }
        }
        assert_eq!(t.held(f, Slot::MainHand).as_deref(), item);
        at
    };
    let gaps = |at: Vec<i32>| at.windows(2).map(|w| w[1] - w[0]).collect::<Vec<i32>>();
    let easy = gaps(throws("easy", Some("minecraft:ice_ball")));
    assert!(easy.len() >= 2 && easy.iter().all(|&d| d == 60), "{easy:?}");
    let hard = gaps(throws("hard", Some("minecraft:ice_ball")));
    assert!(hard.len() >= 5 && hard.iter().all(|d| (15..=30).contains(d)), "{hard:?}");
    assert!(throws("hard", None).is_empty());
}

/// `Frostbite.doHurtTarget`: `new MobEffectInstance(MobEffects.FREEZING, 60)` on a living target.
#[test]
fn a_frostbite_freezes_what_it_hits() {
    let mut t = T::new();
    let f = t.create("frostbite", [0.5, 1.0, 0.5]);
    let cow = t.create("cow", [1.5, 1.0, 0.5]);
    let (i, j) = (t.index(f), t.index(cow));
    assert!(t.sim.mob_do_hurt_target(i, j));
    let e = &t.sim.living_by_id(cow).unwrap().effects;
    assert_eq!(e.iter().map(|e| (e.id, e.duration, e.amplifier)).collect::<Vec<_>>(), [("minecraft:freezing", 60, 0)]);
}

/// `Frostbite.makeStuckInBlock` leaves out powder snow.
#[test]
fn powder_snow_does_not_slow_a_frostbite() {
    let far = |id: &str| {
        let mut t = T::new();
        for x in 0..=6 {
            t.put((x, 1, 0), "powder_snow");
        }
        let tag = format!("{{id:{id},Motion:[0.5d,0d,0d]}}");
        let z = t.sim.load_entity(&rdk_core::nbt::from_snbt(&tag).unwrap(), Some([0.5, 1.0, 0.5])).unwrap();
        t.sim.run(4);
        t.sim.entities()[t.index(z)].pos[0]
    };
    assert!(far("frostbite") > far("zombie") + 0.2);
}

/// `Bogged.shear` uses the `shearing/bogged` table.
#[test]
fn shearing_a_bogged() {
    let mut t = T::new();
    let b = t.create("bogged", [0.5, 1.0, 0.5]);
    assert!(t.sim.shear_mob(b, None, Some(&stack("minecraft:shears"))));
    let items = t.items();
    assert!(!items.is_empty());
    assert!(items.iter().all(|i| i.ends_with("mushroom")), "{items:?}");
    assert!(!t.sim.shear_mob(b, None, Some(&stack("minecraft:shears"))));
}

/// `Parched.canBeAffected`.
#[test]
fn a_parched_is_not_weakened() {
    let mut t = T::new();
    let p = t.create("parched", [0.5, 1.0, 0.5]);
    assert!(!t.sim.add_effect(p, "weakness", 100, 0));
    assert!(t.sim.add_effect(p, "slowness", 100, 0));
}

/// `Mob.dropCustomDeathLoot`: a piece with a drop chance of 2 always drops, but one at the default
/// of 0.085 needs a player's kill.
#[test]
fn kept_equipment_drops_and_the_rest_needs_a_player() {
    let mut t = T::new();
    let opts = MobOptions {
        reason: None,
        living: LivingOptions {
            equipment: vec![
                (Slot::OffHand, stack("minecraft:nautilus_shell")),
                (Slot::Head, stack("minecraft:iron_helmet")),
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    let z = t.summon("drowned", [0.5, 1.0, 0.5], opts);
    let i = t.index(z);
    t.sim.mob_set_guaranteed_drop(i, Slot::OffHand);
    assert!(t.sim.damage_entity(z, "magic", 1000.0));
    t.sim.run(1);
    let items = t.items();
    assert!(items.contains(&"minecraft:nautilus_shell".to_string()), "{items:?}");
    assert!(!items.contains(&"minecraft:iron_helmet".to_string()), "{items:?}");
}

/// `Mob.aiStep` calls `equipItemIfPossible`, which makes the drop certain and keeps the zombie from
/// despawning.
#[test]
fn a_looting_zombie_picks_up_a_sword() {
    let mut t = T::new();
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    t.sim.mob_by_id_mut(z).unwrap().can_pick_up_loot = true;
    t.sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "minecraft:iron_sword", 1, 900_000);
    t.sim.run(2);
    assert_eq!(t.held(z, Slot::MainHand).as_deref(), Some("minecraft:iron_sword"));
    let m = t.sim.mob_by_id(z).unwrap();
    assert!(m.persistent);
    assert_eq!(m.drop_chances[Slot::MainHand as usize], 2.0);
    assert!(t.items().is_empty());
}

/// `Zombie.hurtServer` calls another zombie 7 to 40 blocks away on dark enough ground.
/// `reinforcement_caller_charge` takes 0.05 off the caller's chance.
#[test]
fn a_hurt_zombie_calls_reinforcements_on_hard_at_night() {
    let mut t = T::hard();
    for x in -48i32..=48 {
        for z in -48i32..=48 {
            if x.abs() > 16 || z.abs() > 16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "grass_block[snowy=false]");
            }
        }
    }
    t.sim.set_clock(18000);
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.living_by_id_mut(z).unwrap().attributes.set_base("minecraft:spawn_reinforcements", 1.0);
    let mut called = false;
    for _ in 0..20 {
        t.sim.run(1);
        t.sim.damage_entity_by(z, "minecraft:player_attack", 0.5, p);
        if t.of_type("minecraft:zombie").len() > 1 {
            called = true;
            break;
        }
    }
    assert!(called, "no reinforcement came");
    let others: Vec<u64> = t.of_type("minecraft:zombie").into_iter().filter(|&u| u != z).collect();
    let r = others[0];
    assert_eq!(t.sim.mob_by_id(r).unwrap().target, Some(p));
    let caller = t.sim.living_by_id(z).unwrap();
    let m = caller.attributes.modifier("minecraft:spawn_reinforcements", "minecraft:reinforcement_caller_charge").unwrap();
    assert_eq!(m.amount, -0.05);
    let callee = t.sim.living_by_id(r).unwrap();
    assert!(callee.attributes.modifier("minecraft:spawn_reinforcements", "minecraft:reinforcement_callee_charge").is_some());
}

#[test]
fn a_giant_does_nothing() {
    let mut t = T::new();
    let g = t.summon("giant", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(20);
    assert!(t.alive(g));
    assert!(t.sim.mob_by_id(g).unwrap().goals.goals.is_empty());
    assert!(!t.notes_say("own AI is not copied"));
}

/// `Zombie.convertVillagerToZombieVillager` makes the trades first if there are none, and
/// `finishConversion` gives everything back. The cure gives 20 major and 25 minor positive gossip.
#[test]
fn a_cured_zombie_villager_keeps_its_profession_trades_and_gossip() {
    use rdk_sim::mob::kinds::villager::{GossipType, Profession, VillagerData, VillagerExt};
    let mut t = T::new();
    let player = t.sim.add_player([8.5, 1.0, 0.5], &PlayerOptions::default());
    let v = t.create("villager", [0.5, 1.0, 0.5]);
    let i = t.index(v);
    {
        let e = t.sim.mob_ext_mut::<VillagerExt>(i).unwrap();
        e.data = VillagerData { profession: Profession::Librarian, level: 2, ..e.data };
        e.xp = 15;
        e.gossips.add(77, GossipType::Trading, 9);
    }
    let offers = t.sim.villager_offers(i);
    assert!(!offers.is_empty());
    assert!(t.sim.convert_villager_to_zombie_villager(i));
    let zv = t.of_type("minecraft:zombie_villager")[0];
    let z = t.zombie_ext(zv);
    assert_eq!((z.villager_data.profession, z.villager_data.level, z.villager_xp), (Profession::Librarian, 2, 15));
    assert_eq!(z.trade_offers.as_ref(), Some(&offers));
    assert_eq!(z.gossips.as_ref().map(|g| g.get(77, GossipType::Trading)), Some(9));

    let zi = t.index(zv);
    t.sim.add_effect(zv, "minecraft:weakness", 2000, 0);
    assert!(t.sim.cure_zombie_villager(zv, Some(player)));
    t.sim.mob_ext_mut::<ZombieExt>(zi).unwrap().villager_conversion_time = 2;
    t.sim.run(2);
    let back = t.of_type("minecraft:villager");
    assert_eq!(back.len(), 1);
    let e = t.sim.mob_ext::<VillagerExt>(t.index(back[0])).unwrap();
    assert_eq!((e.data.profession, e.data.level, e.xp), (Profession::Librarian, 2, 15));
    assert_eq!(e.offers.as_ref(), Some(&offers));
    assert_eq!(e.gossips.get(77, GossipType::Trading), 9);
    assert_eq!(e.gossips.get(player, GossipType::MajorPositive), 20);
    assert_eq!(e.gossips.get(player, GossipType::MinorPositive), 25);
}

/// `ServerChunkCache.tickSpawningChunk` counts chunks whose centre is within 128 blocks of a
/// player, but not of a spectator.
#[test]
fn chunks_near_a_player_count_inhabited_time() {
    let mut t = T::hard();
    t.sim.add_player([8.0, 1.0, 8.0], &PlayerOptions { spectator: true, ..Default::default() });
    t.sim.run(5);
    assert_eq!(t.sim.inhabited_time(0, 0), 0);
    t.sim.add_player([8.0, 1.0, 8.0], &PlayerOptions::default());
    t.sim.run(5);
    assert_eq!(t.sim.inhabited_time(0, 0), 5);
    // The centre of chunk (-7, 0) is 112 blocks away, and that of (8, 0) exactly 128, which is too
    // far.
    assert_eq!(t.sim.inhabited_time(-7, 0), 5);
    assert_eq!(t.sim.inhabited_time(8, 0), 0);
    assert_eq!(t.sim.inhabited_time(6, 6), 0);
    // Half of the 3600000 ticks that count, at the new moon: 3 * (0.75 + 0.25 + 0.5).
    t.sim.set_clock(1536000 + 4 * 24000);
    t.sim.set_inhabited_time(0, 0, 1800000);
    assert_eq!(t.sim.current_difficulty_at(Pos::new(3, 1, 3)).effective, 4.5);
    assert_eq!(t.sim.current_difficulty_at(Pos::new(300, 1, 3)).effective, 3.0);
}

/// `LivingEntity.getSpeed` is what the move control last set, here half of 0.23, and
/// `PathNavigation.doStuckDetection` reads it.
#[test]
fn a_slow_walkers_navigation_sees_its_slow_speed() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    t.sim.run(2);
    let i = t.index(z);
    assert!(t.sim.mob_move_to(i, [8.5, 1.0, 0.5], 0.5));
    t.sim.run(3);
    assert_eq!(t.sim.path_mob(t.index(z)).speed, (0.5 * 0.23f32 as f64) as f32);
}

/// `Mob.asValidTarget` filters both `setTarget` and `getTarget`.
#[test]
fn a_creative_player_is_no_target() {
    let mut t = T::new();
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    let creative = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    let p = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let (i, c, j) = (t.index(z), t.index(creative), t.index(p));
    t.sim.mob_set_target(i, Some(c));
    assert_eq!(t.sim.mob(i).target, None);
    t.sim.mob_set_target(i, Some(j));
    assert_eq!(t.sim.mob_target(i), Some(j));
    t.sim.living_by_id_mut(p).unwrap().player.as_mut().unwrap().creative = true;
    assert_eq!(t.sim.mob_target(i), None);
}

/// `Mob.isWithinMeleeAttackRange`: `AttackRange` gives mobs half of its reaches of 2 and 4.5, so a
/// spear hits from 1 to 2.25.
#[test]
fn a_spear_reaches_farther_and_not_near() {
    let mut t = T::new();
    let opts = |held: Option<&str>| MobOptions {
        reason: None,
        no_ai: true,
        living: LivingOptions {
            equipment: held.map(|h| (Slot::MainHand, stack(h))).into_iter().collect(),
            ..Default::default()
        },
        ..Default::default()
    };
    let spear = t.summon("zombie", [0.5, 1.0, 0.5], opts(Some("minecraft:iron_spear")));
    let bare = t.summon("zombie", [0.5, 1.0, 0.5], opts(None));
    // The zombies are 0.6 wide and the cows 0.9, so the gaps are 0.5, 2 and 2.5.
    let cows = [1.75, 3.25, 3.75].map(|x| t.summon("cow", [x, 1.0, 0.5], opts(None)));
    let within = |z: u64| cows.map(|c| t.sim.mob_within_melee_range(t.index(z), t.index(c)));
    assert_eq!(within(spear), [false, true, false]);
    assert_eq!(within(bare), [true, false, false]);
}

/// `Zombie.hurtServer` needs `isSpawningMonsters` to call for reinforcements.
#[test]
fn no_reinforcements_come_when_monsters_do_not_spawn() {
    let mut d = GameData::from_json(json()).unwrap();
    d.settings.difficulty = "hard".into();
    d.settings.game_rules.insert("spawn_mobs".into(), "true".into());
    d.settings.game_rules.insert("spawn_monsters".into(), "false".into());
    let mut t = T::with_data(Arc::new(d));
    for x in -48i32..=48 {
        for z in -48i32..=48 {
            t.put((x, -1, z), "stone");
            t.put((x, 0, z), "grass_block[snowy=false]");
        }
    }
    t.sim.set_clock(18000);
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.living_by_id_mut(z).unwrap().attributes.set_base("minecraft:spawn_reinforcements", 1.0);
    for _ in 0..20 {
        t.sim.run(1);
        t.sim.damage_entity_by(z, "minecraft:player_attack", 0.5, p);
    }
    assert_eq!(t.of_type("minecraft:zombie"), [z]);
}

/// `LivingEntity.igniteForTicks` scales the 160 ticks of `Mob.burnUndead` by `burning_time`.
#[test]
fn the_sun_burns_a_zombie_for_its_burning_time() {
    let mut t = T::new();
    t.sim.set_clock(6000);
    let z = t.create("zombie", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(z).unwrap().attributes.set_base("minecraft:burning_time", 0.5);
    let fire = (0..600).find_map(|_| {
        t.sim.run(1);
        Some(t.sim.entity_fire(z)).filter(|&f| f > 0)
    });
    assert_eq!(fire, Some(80));
}

/// `Mob.getNavigation` and `getMoveControl` of a mob that steers another mob are those of the
/// vehicle.
#[test]
fn a_chicken_jockey_steers_its_chicken() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let chicken = t.create("chicken", [-8.5, 1.0, 0.5]);
    let z = t.summon("zombie", [-8.5, 1.0, 0.5], MobOptions { reason: None, age: Some(-1), ..Default::default() });
    assert!(t.sim.start_riding(z, chicken));
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    let (i, j) = (t.index(z), t.index(p));
    t.sim.mob_set_target(i, Some(j));
    t.sim.run(60);
    let at = t.sim.entities()[t.index(chicken)].pos;
    assert!(at[0] > -5.0, "the chicken stands at {at:?}");
}

/// `Mob.getControllingPassenger` leaves out `#non_controlling_rider`.
#[test]
fn a_slime_does_not_steer_what_it_rides() {
    let mut t = T::new();
    for (rider, steers) in [("slime", false), ("zombie", true)] {
        let pig = t.create("pig", [0.5, 1.0, 0.5]);
        let r = t.create(rider, [0.5, 1.0, 0.5]);
        assert!(t.sim.start_riding(r, pig));
        assert_eq!(t.sim.mob_has_controlling_passenger(t.index(pig)), steers, "{rider}");
    }
}

/// `AmphibiousPathNavigation.canNavigateGround` is true, and `GoalUtils.hasGroundPathNavigation`
/// needs it for breaking doors.
#[test]
fn a_drowned_navigates_ground() {
    let mut t = T::new();
    let d = t.create("drowned", [0.5, 1.0, 0.5]);
    assert!(t.sim.mob_has_ground_nav(t.index(d)));
}

/// `AbstractSkeleton.performRangedAttack` raises the aim by the distance times `0.05 * 4.0`, as a
/// double. Two shots from the same seed spread alike, so only the aim differs.
#[test]
fn a_skeleton_aims_up_by_four_times_its_arrows_gravity() {
    let shot = |at: [f64; 3]| {
        let mut t = T::new();
        let s = t.summon("skeleton", [0.5, 1.0, 0.5], MobOptions::default());
        let p = t.sim.add_player(at, &PlayerOptions::default());
        let (i, j) = (t.index(s), t.index(p));
        let k = t.sim.mob_bow_attack(i, j, 1.0);
        let arrow = &t.sim.entities()[k];
        let (across, up) = (at[0] - 0.5, at[1] + 1.8f32 as f64 * 0.3333333333333333 - arrow.pos[1]);
        let aim = up + across * (0.05 * 4.0);
        (arrow.vel[1] / 1.6f32 as f64, aim / across.hypot(aim))
    };
    let ((near, near_aim), (far, far_aim)) = (shot([10.5, 1.0, 0.5]), shot([20.5, 41.0, 0.5]));
    assert!(((far - near) - (far_aim - near_aim)).abs() < 1e-12, "{} {}", far - near, far_aim - near_aim);
}
