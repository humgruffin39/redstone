//! Spawn rules: `SpawnPlacements.checkSpawnRules` with the predicates the types register
//! (`Monster.checkMonsterSpawnRules` and its darkness, `Animal.checkAnimalSpawnRules`, the
//! peaceful refusal, and the bat's, drowned's, guardian's, husk's, strider's and silverfish's
//! own). The cases are built so no draw decides them. Expected values are worked out from the
//! game's Java, not recorded from a running game.

use rdk_core::BlockState;
use rdk_core::Pos;
use rdk_core::data::GameData;
use rdk_sim::{PlayerOptions, Rules, Sim, SpawnReason};
use std::sync::{Arc, OnceLock};

const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");

fn load() -> GameData {
    let text = std::fs::read_to_string(PATH).unwrap_or_else(|_| panic!("no game data at {PATH}"));
    GameData::from_json(&text).expect("game data")
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(load())).clone()
}

/// A sim on `data` with a stone floor from -8 to 8 at y 0.
fn sim_on(data: Arc<GameData>) -> Sim {
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    fill(&mut sim, Pos::new(-8, 0, -8), Pos::new(8, 0, 8), "stone");
    sim
}

/// A sim on the instance's difficulty (easy).
fn sim() -> Sim {
    sim_on(data())
}

fn fill(sim: &mut Sim, a: Pos, b: Pos, block: &str) {
    let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    for x in a.x..=b.x {
        for y in a.y..=b.y {
            for z in a.z..=b.z {
                sim.put(Pos::new(x, y, z), s);
            }
        }
    }
}

/// A stone room around the two blocks at (0, 1, 0) and (0, 2, 0), with no light in it.
fn dark_room(sim: &mut Sim) -> Pos {
    fill(sim, Pos::new(-2, 1, -2), Pos::new(2, 4, 2), "stone");
    fill(sim, Pos::new(0, 1, 0), Pos::new(0, 2, 0), "air");
    Pos::new(0, 1, 0)
}

/// In the dark, with no sky light, no block light and a brightness of 0, `isDarkEnoughToSpawn`
/// holds whatever it draws; stone below is a valid spawn (`isFaceSturdy` up, no light).
#[test]
fn a_zombie_spawns_on_stone_in_the_dark() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    assert_eq!(sim.sky_light(pos), 0);
    assert_eq!(sim.block_light(pos), 0);
    assert!(sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Natural, pos));
    assert!(sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Spawner, pos));
}

/// The overworld's `monsterSpawnBlockLightLimit` is 0: any block light refuses, even for a
/// spawner. Only a trial spawner `ignoresLightRequirements`.
#[test]
fn block_light_stops_a_zombie_but_for_a_trial_spawner() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    fill(&mut sim, Pos::new(1, 1, 0), Pos::new(1, 1, 0), "glowstone");
    assert!(sim.block_light(pos) > 0);
    assert!(!sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Natural, pos));
    assert!(!sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Spawner, pos));
    assert!(sim.spawn_rules_allow("minecraft:zombie", SpawnReason::TrialSpawner, pos));
}

/// Glass is `isValidSpawn(Blocks::never)`, which `checkMobSpawnRules` skips for a spawner. Stone
/// under the glass keeps the sky light from below out.
#[test]
fn glass_refuses_a_natural_zombie_but_not_a_spawner() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    fill(&mut sim, Pos::new(0, -1, 0), Pos::new(0, -1, 0), "stone");
    fill(&mut sim, pos.below(), pos.below(), "glass");
    assert_eq!(sim.sky_light(pos), 0);
    assert!(!sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Natural, pos));
    assert!(sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Spawner, pos));
}

/// `checkAnimalSpawnRules`: `#animals_spawnable_on` below (grass, not stone) and a raw
/// brightness over 8, which a trial spawner does without.
#[test]
fn a_cow_needs_grass_and_light() {
    let mut sim = sim();
    let open = Pos::new(5, 1, 5);
    assert!(!sim.spawn_rules_allow("minecraft:cow", SpawnReason::Natural, open));
    fill(&mut sim, open.below(), open.below(), "grass_block");
    assert!(sim.spawn_rules_allow("minecraft:cow", SpawnReason::Natural, open));

    let pos = dark_room(&mut sim);
    fill(&mut sim, pos.below(), pos.below(), "grass_block");
    assert!(!sim.spawn_rules_allow("minecraft:cow", SpawnReason::Natural, pos));
    assert!(!sim.spawn_rules_allow("minecraft:cow", SpawnReason::Spawner, pos));
    assert!(sim.spawn_rules_allow("minecraft:cow", SpawnReason::TrialSpawner, pos));
}

/// On peaceful a type built `notInPeaceful` never spawns; others go on to their rules.
#[test]
fn peaceful_refuses_monsters_only() {
    let mut data = load();
    data.settings.difficulty = "peaceful".to_string();
    let mut sim = sim_on(Arc::new(data));
    let open = Pos::new(5, 1, 5);
    fill(&mut sim, open.below(), open.below(), "grass_block");
    assert!(sim.spawn_rules_allow("minecraft:cow", SpawnReason::Natural, open));
    let pos = dark_room(&mut sim);
    assert!(!sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Spawner, pos));
    assert!(!sim.spawn_rules_allow("minecraft:slime", SpawnReason::Spawner, pos));
    assert!(!sim.spawn_rules_allow("minecraft:magma_cube", SpawnReason::Spawner, pos));
}

/// `checkSlimeSpawnRules` for a spawner is `checkMobSpawnRules`, which a spawner passes.
#[test]
fn a_spawner_slime_spawns_anywhere() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    fill(&mut sim, pos.below(), pos.below(), "glass");
    assert!(sim.spawn_rules_allow("minecraft:slime", SpawnReason::Spawner, pos));
}

/// `checkBatSpawnRules` refuses at or above the `WORLD_SURFACE` heightmap before it draws.
#[test]
fn no_bat_at_the_surface() {
    let mut sim = sim();
    let open = Pos::new(5, 1, 5);
    assert!(!sim.spawn_rules_allow("minecraft:bat", SpawnReason::Natural, open));
    assert!(!sim.spawn_rules_allow("minecraft:bat", SpawnReason::Spawner, open));
}

/// `checkDrownedSpawnRules`: no water below refuses all but a spawner, which in the dark
/// passes without water.
#[test]
fn a_drowned_needs_water_but_for_a_spawner() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    assert!(!sim.spawn_rules_allow("minecraft:drowned", SpawnReason::Natural, pos));
    assert!(sim.spawn_rules_allow("minecraft:drowned", SpawnReason::Spawner, pos));
}

/// `checkGuardianSpawnRules`: water here and below; under a stone roof the sky is out of sight
/// from below the water (`canSeeSkyFromBelowWater`), so its one-in-20 draw does not matter.
#[test]
fn a_guardian_spawns_in_covered_water() {
    let mut sim = sim();
    fill(&mut sim, Pos::new(-2, 1, -2), Pos::new(2, 4, 2), "stone");
    fill(&mut sim, Pos::new(0, 1, 0), Pos::new(0, 2, 0), "water");
    let pos = Pos::new(0, 2, 0);
    assert!(sim.spawn_rules_allow("minecraft:guardian", SpawnReason::Natural, pos));
    assert!(sim.spawn_rules_allow("minecraft:elder_guardian", SpawnReason::Natural, pos));
    let dry = Pos::new(5, 1, 5);
    assert!(!sim.spawn_rules_allow("minecraft:guardian", SpawnReason::Spawner, dry));
}

/// `checkSurfaceMonstersSpawnRules`: a husk needs the sky in sight but for a spawner.
#[test]
fn a_husk_needs_the_sky_but_for_a_spawner() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    assert!(!sim.spawn_rules_allow("minecraft:husk", SpawnReason::Natural, pos));
    assert!(sim.spawn_rules_allow("minecraft:husk", SpawnReason::Spawner, pos));
}

/// `checkStriderSpawnRules`: air above the lava column.
#[test]
fn a_strider_needs_air_above_the_lava() {
    let mut sim = sim();
    fill(&mut sim, Pos::new(3, 1, 3), Pos::new(3, 2, 3), "lava");
    assert!(sim.spawn_rules_allow("minecraft:strider", SpawnReason::Natural, Pos::new(3, 1, 3)));
    fill(&mut sim, Pos::new(3, 3, 3), Pos::new(3, 3, 3), "stone");
    assert!(!sim.spawn_rules_allow("minecraft:strider", SpawnReason::Natural, Pos::new(3, 1, 3)));
}

/// `checkSilverfishSpawnRules`: no survival player within 5 blocks but for a spawner.
#[test]
fn a_silverfish_shuns_a_near_player() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    assert!(sim.spawn_rules_allow("minecraft:silverfish", SpawnReason::Natural, pos));
    sim.add_player([3.5, 1.0, 0.5], &PlayerOptions::default());
    assert!(!sim.spawn_rules_allow("minecraft:silverfish", SpawnReason::Natural, pos));
    assert!(sim.spawn_rules_allow("minecraft:silverfish", SpawnReason::Spawner, pos));
}

/// A type with no registered predicate, such as an allay, passes.
#[test]
fn an_unregistered_type_passes() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    assert!(sim.spawn_rules_allow("minecraft:allay", SpawnReason::Natural, pos));
}

/// `Monster.checkColdVariantSpawnRules`: a stray and a frostbite need the sky in sight, over
/// powder snow too, but for a spawner or a biome of `#spawns_cold_variants_underground`.
#[test]
fn cold_variants_spawn_underground_only_in_ice_caves() {
    for (biome, underground) in [("snowy_plains", false), ("ice_caves", true)] {
        let mut rules = Rules::detect(&data());
        assert!(rules.set_biome(&data(), biome));
        let mut sim = Sim::new(data(), rules);
        sim.seed(1);
        fill(&mut sim, Pos::new(-8, 0, -8), Pos::new(8, 0, 8), "stone");
        let pos = dark_room(&mut sim);
        for id in ["minecraft:stray", "minecraft:frostbite"] {
            assert_eq!(sim.spawn_rules_allow(id, SpawnReason::Natural, pos), underground, "{id} in {biome}");
            assert!(sim.spawn_rules_allow(id, SpawnReason::Spawner, pos), "{id} in {biome}");
        }
    }
}

/// `Blocks`: only a polar bear spawns on brittle ice, as on ice, and nothing on a honey block.
#[test]
fn brittle_ice_takes_polar_bears_and_honey_nothing() {
    let mut sim = sim();
    let pos = dark_room(&mut sim);
    for (floor, zombie) in [("stone", true), ("brittle_ice", false), ("honey_block", false)] {
        fill(&mut sim, Pos::new(0, 0, 0), Pos::new(0, 0, 0), floor);
        assert_eq!(sim.spawn_rules_allow("minecraft:zombie", SpawnReason::Natural, pos), zombie, "{floor}");
    }
}
