//! Natural spawning (`NaturalSpawner`, `LocalMobCapCalculator`, `PotentialCalculator` and
//! `ServerChunkCache.tickChunks`). Expected draws and outcomes are worked out from the game's
//! Java, not recorded from a running game. The floors lie at the bottom of the world, where half
//! the spots drawn in a chunk are on them.

use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Pos};
use rdk_sim::mob::SpawnReason;
use rdk_sim::natural_spawner::MobCategory;
use rdk_sim::{Dimension, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

/// Just past midnight of a day with a new moon, in ticks of the clock: at 18000 itself
/// `VillageSiege` draws.
const MIDNIGHT: i64 = 4 * 24000 + 18001;
/// Noon.
const NOON: i64 = 6000;
/// The floors' height, and that of what stands on them.
const FLOOR: i32 = -64;
const ON: i32 = FLOOR + 1;

fn load() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

/// [`made_data`], kept between tests.
fn data(spawns: Value, costs: Value, on: &[&str]) -> Arc<GameData> {
    static MADE: Mutex<BTreeMap<String, Arc<GameData>>> = Mutex::new(BTreeMap::new());
    let key = format!("{spawns} {costs} {on:?}");
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    made.entry(key)
        .or_insert_with(|| Arc::new(made_data(spawns, costs, on)))
        .clone()
}

/// Game data with one biome, `minecraft:test`, whose `natural_mob_spawns` are `spawns` and
/// `costs`, and with the game rules `on` true and the other spawning rules false.
fn made_data(spawns: Value, costs: Value, on: &[&str]) -> GameData {
    let mut d = load();
    let settings = json!({ "spawns_by_category": spawns, "spawn_costs": costs });
    d.biomes.insert(
        "minecraft:test".into(),
        json!({
            "has_precipitation": false,
            "temperature": 0.8,
            "attributes": {
                "minecraft:gameplay/natural_mob_spawns": { "modifier": "overlay", "argument": settings },
            },
        }),
    );
    d.registry_tags.insert("minecraft:worldgen/biome".into(), Default::default());
    for rule in ["spawn_mobs", "spawn_monsters", "spawn_phantoms", "spawn_patrols", "spawn_wandering_traders"] {
        d.settings.game_rules.insert(rule.into(), on.contains(&rule).to_string());
    }
    d
}

/// A world on [`data`] with natural spawning on, `tweak` changing its rules, and the clock at
/// `clock`.
fn world_with(d: Arc<GameData>, clock: i64, seed: u64, tweak: impl FnOnce(&mut Rules)) -> Sim {
    let mut rules = Rules::detect(&d);
    assert!(!rules.natural_spawning, "it is asked for, never detected");
    rules.random_tick_speed = 0;
    rules.advance_weather = false;
    rules.advance_time = false;
    rules.natural_spawning = true;
    assert!(rules.set_biome(&d, "test"));
    tweak(&mut rules);
    let mut sim = Sim::new(d, rules);
    sim.seed(seed);
    sim.start_at(1, clock);
    sim
}

fn world(spawns: Value, costs: Value, on: &[&str], clock: i64, seed: u64) -> Sim {
    world_with(data(spawns, costs, on), clock, seed, |_| {})
}

fn fill(sim: &mut Sim, a: (i32, i32, i32), b: (i32, i32, i32), block: &str) {
    let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    for x in a.0..=b.0 {
        for y in a.1..=b.1 {
            for z in a.2..=b.2 {
                sim.put(Pos::new(x, y, z), s);
            }
        }
    }
}

const MONSTERS: &[&str] = &["spawn_mobs", "spawn_monsters"];

fn one(id: &str, count: i32) -> Value {
    json!([{ "type": id, "count": count, "weight": 1 }])
}

fn player(sim: &mut Sim, x: f64, z: f64) -> u64 {
    sim.add_player([x, ON as f64, z], &PlayerOptions { creative: true, ..Default::default() })
}

/// The living mobs: id, type and where.
fn mobs(sim: &Sim) -> Vec<(u64, String, [f64; 3])> {
    let alive = sim.entities().iter().filter(|e| e.alive);
    alive
        .filter_map(|e| sim.mob_by_id(e.uid).map(|_| (e.uid, sim.living_by_id(e.uid).unwrap().type_id().to_string(), e.pos)))
        .collect()
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The chunks `ChunkMap.collectSpawningChunks` finds for a player at x, z.
fn spawning_chunks(x: f64, z: f64) -> i32 {
    let near = |c: i32, p: f64| ((c * 16 + 8) as f64 - p).powi(2);
    (-20..20).flat_map(|cx| (-20..20).map(move |cz| (cx, cz))).filter(|&(cx, cz)| near(cx, x) + near(cz, z) < 16384.0).count()
        as i32
}

/// In the void: `Util.shuffle` over the chunks within 128 blocks, then for each chunk and each
/// category under its cap `nextInt(16)` twice and `nextInt(1)` for the height, `minY`, too low to
/// go on. Creatures wait for a game time divisible by 400.
#[test]
fn the_void_draws_a_spot_per_chunk_and_category() {
    for (time, categories) in [(1, 6), (399, 7)] {
        let mut s = world(json!({}), json!({}), MONSTERS, MIDNIGHT, 5);
        s.start_at(time, MIDNIGHT);
        player(&mut s, 8.5, 8.5);
        let n = spawning_chunks(8.5, 8.5);
        assert!((190..=210).contains(&n), "{n}");
        let mut r: LegacyRandom = s.level_random();
        for i in (2..=n).rev() {
            r.next_int(i);
        }
        for _ in 0..n * categories {
            r.next_int(16);
            r.next_int(16);
            r.next_int(1);
        }
        // `CatSpawner`: its first tick is due at once: `getRandomPlayer`, then both offsets.
        r.next_int(1);
        for _ in 0..2 {
            r.next_int(24);
            r.next_bool();
        }
        s.tick();
        assert_eq!(s.level_random().next_long(), r.next_long(), "at {time}");
    }
}

/// `Rules::natural_spawning` off: nothing spawns and nothing more is drawn, whatever the rules.
#[test]
fn it_is_off_unless_asked_for() {
    let spawns = json!({ "monster": one("minecraft:zombie", 4) });
    let mut s = world_with(data(spawns, json!({}), MONSTERS), MIDNIGHT, 1, |r| r.natural_spawning = false);
    fill(&mut s, (30, FLOOR, -16), (61, FLOOR, 15), "stone");
    player(&mut s, 0.5, 0.5);
    let mut before = s.level_random();
    for _ in 0..50 {
        s.tick();
    }
    assert!(mobs(&s).is_empty());
    assert_eq!(s.level_random().next_long(), before.next_long());
}

/// `isRightDistanceToPlayerAndSpawnPoint` and `isValidSpawnPostitionForType`: over 24 blocks from
/// the nearest player and from the spawn point, and no further than a monster's 128.
#[test]
fn monsters_spawn_between_24_and_128_blocks_away() {
    let spawns = json!({ "monster": one("minecraft:creeper", 4) });
    let mut s = world_with(data(spawns, json!({}), MONSTERS), MIDNIGHT, 3, |r| {
        r.respawn_point = Some(Pos::new(64, ON, 0));
    });
    fill(&mut s, (-8, FLOOR, -8), (150, FLOOR, 7), "stone");
    let p = player(&mut s, 0.5, 0.5);
    let mut seen = BTreeSet::new();
    let mut all = Vec::new();
    for _ in 0..200 {
        s.tick();
        for (uid, id, at) in mobs(&s) {
            assert_eq!(id, "minecraft:creeper");
            if seen.insert(uid) {
                // It has had one tick of its own since.
                let from = s.entities().iter().find(|e| e.uid == p).unwrap().pos;
                assert!((23.5..128.5).contains(&dist(at, from)), "{at:?}");
                assert!(dist(at, [64.5, ON as f64 + 0.5, 0.5]) > 23.5, "{at:?}");
                all.push(at[0]);
            }
        }
    }
    assert!(all.len() > 20, "{}", all.len());
    assert!(all.iter().any(|x| *x < 40.0) && all.iter().any(|x| *x > 90.0));
}

/// `canSpawnForCategoryGlobal`: with 289 chunks about a lone player, 70 monsters stop more from
/// coming; persistent ones do not count (`Mob.isPersistenceRequired`).
#[test]
fn the_monster_cap_counts_what_may_despawn() {
    let spawned = |persistent: bool, n: usize| {
        let spawns = json!({ "monster": one("minecraft:creeper", 4) });
        let mut s = world(spawns, json!({}), MONSTERS, MIDNIGHT, 7);
        fill(&mut s, (30, FLOOR, -16), (61, FLOOR, 15), "stone");
        player(&mut s, 0.5, 0.5);
        for k in 0..n {
            let at = [31.5 + (k % 30) as f64, ON as f64, -15.5 + (k / 30) as f64];
            let opts = MobOptions { persistent, no_ai: true, reason: None, ..Default::default() };
            s.summon_mob("minecraft:zombie", at, &opts).unwrap();
        }
        for _ in 0..40 {
            s.tick();
        }
        mobs(&s).iter().filter(|m| m.1 == "minecraft:creeper").count()
    };
    assert_eq!(spawned(false, 70), 0);
    assert!(spawned(true, 70) > 0);
    // The cap is asked once a tick, so the tick that reaches it may go a little over.
    let n = spawned(false, 60);
    assert!((10..=22).contains(&n), "{n}");
}

/// `isPersistent` categories spawn only when `getGameTime() % 400 == 0`; `spawn_monsters` off
/// keeps the unfriendly category out (`getFilteredSpawningCategories`).
#[test]
fn creatures_come_every_400th_tick() {
    let spawns = json!({ "monster": one("minecraft:zombie", 4), "creature": one("minecraft:sheep", 4) });
    let mut s = world(spawns, json!({}), &["spawn_mobs"], NOON, 11);
    fill(&mut s, (30, FLOOR, -48), (93, FLOOR, 47), "grass_block[snowy=false]");
    player(&mut s, 0.5, 0.5);
    let mut born = Vec::new();
    let mut seen = BTreeSet::new();
    for t in 2..=1601 {
        s.tick();
        for (uid, id, _) in mobs(&s) {
            assert_eq!(id, "minecraft:sheep");
            if seen.insert(uid) {
                born.push(t);
            }
        }
    }
    assert!(!born.is_empty());
    assert!(born.iter().all(|t| t % 400 == 0), "{born:?}");
}

/// A spectator loads chunks but nothing spawns for it. Beside another player far away, whom any
/// such mob would be too far from to stay, its chunks draw nothing either.
#[test]
fn nothing_spawns_for_a_spectator() {
    let run = |spectator: bool, other: bool| {
        let spawns = json!({ "monster": one("minecraft:zombie", 4) });
        let mut s = world(spawns, json!({}), MONSTERS, MIDNIGHT, 1);
        fill(&mut s, (30, FLOOR, -16), (61, FLOOR, 15), "stone");
        if other {
            player(&mut s, 1000.5, 0.5);
        }
        if spectator {
            s.add_player([0.5, ON as f64, 0.5], &PlayerOptions { spectator: true, ..Default::default() });
        }
        for _ in 0..60 {
            s.tick();
        }
        assert!(mobs(&s).is_empty());
        s.level_random().next_long()
    };
    run(true, false);
    assert_eq!(run(true, true), run(false, true));
}

/// The chunks about a spectator raise the global cap (`getNaturalSpawnChunkCount`), unless
/// `spectators_generate_chunks` is off: 70 zombies fill the cap of 289 chunks, not that of 578.
#[test]
fn a_spectator_s_chunks_raise_the_cap() {
    let spawned = |rule: &str| {
        let mut n = 0;
        for seed in 0..10 {
            let mut d = load();
            let settings = json!({ "spawns_by_category": { "monster": one("minecraft:creeper", 4) }, "spawn_costs": {} });
            let attributes = json!({ "minecraft:gameplay/natural_mob_spawns": { "modifier": "overlay", "argument": settings } });
            d.biomes.insert("minecraft:test".into(), json!({ "has_precipitation": false, "temperature": 0.8, "attributes": attributes }));
            d.registry_tags.insert("minecraft:worldgen/biome".into(), Default::default());
            for (rule, on) in [("spawn_mobs", "true"), ("spawn_monsters", "true"), ("spectators_generate_chunks", rule)] {
                d.settings.game_rules.insert(rule.into(), on.into());
            }
            let mut s = world_with(Arc::new(d), MIDNIGHT, seed, |_| {});
            fill(&mut s, (30, FLOOR, -16), (61, FLOOR, 15), "stone");
            player(&mut s, 0.5, 0.5);
            s.add_player([2000.5, ON as f64, 0.5], &PlayerOptions { spectator: true, ..Default::default() });
            // Far from the other player, whose own cap they leave alone; they despawn after the
            // chunks of the first tick have counted them.
            for k in 0..70 {
                let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
                s.summon_mob("minecraft:zombie", [1000.5 + k as f64, ON as f64, 0.5], &opts).unwrap();
            }
            s.tick();
            n += mobs(&s).iter().filter(|m| m.1 == "minecraft:creeper").count();
        }
        n
    };
    assert_eq!(spawned("false"), 0);
    assert!(spawned("true") > 0);
}

/// `PotentialCalculator`: with a charge of 0.7 and a budget of 0.15, as skeletons in a soul sand
/// valley, one more fits only where 0.7 * sum(0.7 / distance) <= 0.15, over 3.27 blocks from any
/// other.
#[test]
fn spawn_costs_keep_mobs_apart() {
    let closest = |costs: Value| {
        let mut closest = f64::INFINITY;
        for seed in 0..6 {
            let spawns = json!({ "monster": one("minecraft:creeper", 4) });
            let mut s = world(spawns, costs.clone(), MONSTERS, MIDNIGHT, seed);
            fill(&mut s, (30, FLOOR, -16), (61, FLOOR, 15), "stone");
            player(&mut s, 0.5, 0.5);
            let mut seen = BTreeSet::new();
            for _ in 0..25 {
                s.tick();
                let all = mobs(&s);
                for (uid, _, at) in &all {
                    if seen.insert(*uid) {
                        let near = all.iter().filter(|o| o.0 != *uid).map(|o| dist(o.2, *at)).fold(f64::INFINITY, f64::min);
                        closest = closest.min(near);
                    }
                }
            }
            assert!(seen.len() > 1);
        }
        closest
    };
    assert!(closest(json!({})) < 2.5);
    // The distance is between blocks; each has moved for a tick since.
    assert!(closest(json!({ "minecraft:creeper": { "energy_budget": 0.15, "charge": 0.7 } })) > 2.3);
}

/// `mobsAt`: on nether bricks anywhere in a fortress's box its own monsters come
/// (`FORTRESS_ENEMIES`); on other floors only in its pieces; the biome's elsewhere.
#[test]
fn a_fortress_has_its_own_monsters() {
    let spawns = json!({ "monster": one("minecraft:creeper", 4) });
    let mut s = world(spawns, json!({}), MONSTERS, MIDNIGHT, 2);
    fill(&mut s, (32, FLOOR, -16), (47, FLOOR, 15), "nether_bricks");
    fill(&mut s, (48, FLOOR, -16), (63, FLOOR, 15), "stone");
    // Two pieces at the ends: the box spans both floors, but no piece is over the stone.
    let piece = |x: i32, z: i32| Area::new(Pos::new(x, FLOOR, z), Pos::new(x + 1, FLOOR + 10, z + 1));
    assert!(s.add_generated_structure("fortress", vec![piece(32, -16), piece(62, 14)]));
    player(&mut s, 0.5, 0.5);
    let mut seen = BTreeSet::new();
    let (mut bricks, mut stone) = (BTreeSet::new(), BTreeSet::new());
    for _ in 0..60 {
        s.tick();
        for (uid, id, at) in mobs(&s) {
            if seen.insert(uid) {
                if at[0] < 47.5 {
                    bricks.insert(id);
                } else if at[0] > 48.5 && at[0] < 61.5 {
                    stone.insert(id);
                }
            }
        }
    }
    let fortress = ["blaze", "zombified_piglin", "wither_skeleton", "skeleton", "magma_cube"].map(|m| format!("minecraft:{m}"));
    assert!(bricks.len() > 1 && bricks.iter().all(|m| fortress.contains(m)), "{bricks:?}");
    assert_eq!(stone.into_iter().collect::<Vec<_>>(), ["minecraft:creeper"]);
}

/// `Structures.bootstrap`: a pillager outpost's box, its pieces grown by 12
/// (`adjustBoundingBox`), spawns pillagers; an ancient city's nothing.
#[test]
fn outposts_and_ancient_cities_override_the_biome() {
    let kinds = |structure: &str| {
        let spawns = json!({ "monster": one("minecraft:creeper", 4) });
        let mut s = world(spawns, json!({}), MONSTERS, MIDNIGHT, 2);
        fill(&mut s, (36, FLOOR, -12), (59, FLOOR, 11), "stone");
        s.add_generated_structure(structure, vec![Area::new(Pos::new(48, FLOOR, 0), Pos::new(48, FLOOR, 0))]);
        player(&mut s, 0.5, 0.5);
        for _ in 0..60 {
            s.tick();
        }
        mobs(&s).into_iter().map(|m| m.1).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
    };
    assert_eq!(kinds("minecraft:pillager_outpost"), ["minecraft:pillager"]);
    assert!(kinds("minecraft:ancient_city").is_empty());
    assert_eq!(kinds("minecraft:igloo"), ["minecraft:creeper"]);
}

/// The structures of the game data, once dumped, say what they override and whether their box is
/// grown, in place of the simulator's own table.
#[test]
fn dumped_structures_say_what_spawns_in_them() {
    let kinds = |structure: Value| {
        let mut d = made_data(json!({ "monster": one("minecraft:creeper", 4) }), json!({}), MONSTERS);
        d.structures = vec![("minecraft:pillager_outpost".into(), structure)];
        let mut s = world_with(Arc::new(d), MIDNIGHT, 2, |_| {});
        fill(&mut s, (36, FLOOR, -12), (59, FLOOR, 11), "stone");
        s.add_generated_structure("pillager_outpost", vec![Area::new(Pos::new(48, FLOOR, 0), Pos::new(48, FLOOR, 0))]);
        player(&mut s, 0.5, 0.5);
        for _ in 0..60 {
            s.tick();
        }
        mobs(&s).into_iter().map(|m| m.1).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
    };
    let monster = json!({ "monster": { "bounding_box": "full", "spawns": one("minecraft:skeleton", 1) } });
    assert_eq!(kinds(json!({ "spawn_overrides": monster, "terrain_adaptation": "beard_thin" })), ["minecraft:skeleton"]);
    // Not grown, its box is the one block of its piece.
    assert!(kinds(json!({ "spawn_overrides": monster })).contains(&"minecraft:creeper".to_string()));
    assert_eq!(kinds(json!({ "spawn_overrides": {}, "terrain_adaptation": "bury" })), ["minecraft:creeper"]);
}

/// A structure keeps its own namespace, and one the game data does not have is noted.
#[test]
fn a_structure_is_found_by_its_whole_id() {
    let mut d = made_data(json!({ "monster": one("minecraft:creeper", 4) }), json!({}), MONSTERS);
    d.structures = vec![("pack:keep".into(), json!({ "spawn_overrides": {}, "terrain_adaptation": "bury" }))];
    let mut s = world_with(Arc::new(d), MIDNIGHT, 2, |_| {});
    let block = Area::new(Pos::new(48, FLOOR, 0), Pos::new(48, FLOOR, 0));
    let noted = |s: &Sim| s.notes().iter().any(|n| n.what.contains("does not have the structure"));
    s.add_generated_structure("pack:keep", vec![block]);
    assert_eq!((s.generated_structures()[0].id.as_str(), noted(&s)), ("pack:keep", false));
    assert_eq!(s.generated_structures()[0].bounds.min, Pos::new(36, FLOOR - 12, -12));
    s.add_generated_structure("fortress", vec![block]);
    assert_eq!((s.generated_structures()[1].id.as_str(), noted(&s)), ("minecraft:fortress", true));
}

/// Without the biome in the game data nothing spawns, and a note says why; each note is made
/// once, however many spots are tried.
#[test]
fn missing_data_is_noted() {
    let mut d = load();
    d.biomes.clear();
    d.settings.game_rules.insert("spawn_mobs".into(), "false".into());
    let d = Arc::new(d);
    let mut rules = Rules::detect(&d);
    rules.natural_spawning = true;
    rules.random_tick_speed = 0;
    let mut s = Sim::new(d, rules);
    fill(&mut s, (30, FLOOR, -16), (61, FLOOR, 15), "stone");
    player(&mut s, 0.5, 0.5);
    for _ in 0..20 {
        s.tick();
    }
    let n = |what: &str| s.notes().iter().filter(|n| n.what.contains(what)).count();
    assert_eq!(n("does not have the biome minecraft:plains"), 1, "{:?}", s.notes());
    assert_eq!(n("the game rule spawn_mobs is off"), 1);
    assert!(mobs(&s).is_empty());
}

/// `Mob.checkDespawn` with each type's `removeWhenFarAway`: over 128 blocks from the player (64
/// for a fish) what may go is gone at once; golems, villagers, allays and most animals stay, and
/// so does what is persistent.
#[test]
fn what_is_far_away_despawns() {
    let left = |id: &str, x: f64, persistent: bool| {
        let mut s = world(json!({}), json!({}), &[], NOON, 1);
        fill(&mut s, (x as i32 - 2, FLOOR, -2), (x as i32 + 2, FLOOR, 2), "stone");
        player(&mut s, 0.5, 0.5);
        let opts = MobOptions { no_ai: true, persistent, reason: None, ..Default::default() };
        s.summon_mob(id, [x + 0.5, ON as f64, 0.5], &opts).unwrap();
        s.tick();
        !mobs(&s).is_empty()
    };
    for id in ["zombie", "camel_husk", "zombie_horse", "hoglin", "zombie_nautilus", "bat", "axolotl"] {
        assert!(!left(id, 140.0, false), "{id}");
        assert!(left(id, 120.0, false), "{id}");
    }
    for id in ["copper_golem", "snow_golem", "iron_golem", "shulker", "villager", "allay", "sheep", "warden", "chicken"] {
        assert!(left(id, 140.0, false), "{id}");
    }
    assert!(left("zombie", 140.0, true));
    assert!(!left("cod", 70.0, false));
    assert!(left("cod", 60.0, false));
}

/// `MobCategory`: the caps and flags the enum is built with.
#[test]
fn categories_are_the_games() {
    let caps: Vec<_> = MobCategory::SPAWNING.iter().map(|c| (c.name(), c.max_per_chunk(), c.friendly(), c.persistent(), c.despawn_distance())).collect();
    assert_eq!(
        caps,
        [
            ("monster", 70, false, false, 128),
            ("creature", 10, true, true, 128),
            ("ambient", 15, true, false, 128),
            ("axolotls", 5, true, false, 128),
            ("underground_water_creature", 5, true, false, 128),
            ("water_creature", 5, true, false, 128),
            ("water_ambient", 20, true, false, 64),
        ]
    );
}

/// `EntityType.getCategory`, as `EntityTypes` registers a few of each.
#[test]
fn types_are_in_the_game_s_categories() {
    for (category, types) in [
        (MobCategory::Monster, &["zombie", "slime", "phantom", "shulker", "zombified_piglin", "zombie_horse", "camel_husk"][..]),
        (MobCategory::Creature, &["sheep", "strider", "skeleton_horse", "tadpole", "wandering_trader", "happy_ghast"]),
        (MobCategory::Ambient, &["bat"]),
        (MobCategory::Axolotls, &["axolotl"]),
        (MobCategory::UndergroundWaterCreature, &["glow_squid"]),
        (MobCategory::WaterCreature, &["dolphin", "nautilus", "squid"]),
        (MobCategory::WaterAmbient, &["cod", "pufferfish", "salmon", "tropical_fish"]),
        (MobCategory::Misc, &["villager", "iron_golem", "snow_golem", "copper_golem", "player", "item"]),
    ] {
        for t in types {
            assert_eq!(MobCategory::of(&format!("minecraft:{t}")), category, "{t}");
        }
    }
}

/// The Nether's floor is at y 0 (`level.getMinY()`), from which `getRandomPosWithin` draws, and
/// its custom spawners are none (`MinecraftServer.createLevels`).
#[test]
fn the_nether_spawns_from_its_own_floor() {
    let spawns = json!({ "monster": one("minecraft:magma_cube", 4) });
    let mut s = world_with(data(spawns, json!({}), MONSTERS), NOON, 6, |r| r.dimension = rdk_sim::Dimension::TheNether);
    fill(&mut s, (30, 0, -16), (61, 0, 15), "netherrack");
    s.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    for _ in 0..40 {
        s.tick();
    }
    let all = mobs(&s);
    // Half the spots drawn between 0 and 1 are on the floor; between -64 and 1 one in 66 is.
    assert!(all.len() > 15, "{}", all.len());
    assert!(all.iter().all(|m| m.1 == "minecraft:magma_cube"));
}

/// Lit by lava or fire, the Nether still spawns monsters: a block light up to 7 passes, with no
/// sky light to refuse some of them.
#[test]
fn the_nether_spawns_monsters_in_dim_light() {
    let spawns = json!({ "monster": one("minecraft:wither_skeleton", 4) });
    let mut s = world_with(data(spawns, json!({}), MONSTERS), NOON, 6, |r| r.dimension = rdk_sim::Dimension::TheNether);
    fill(&mut s, (30, 0, -16), (61, 0, 15), "netherrack");
    // Magma blocks light the blocks above them to 2 and those next to that to 1.
    for x in (30..=61).step_by(2) {
        fill(&mut s, (x, 0, -16), (x, 0, 15), "magma_block");
    }
    s.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    s.tick();
    assert!((30..=61).all(|x| (1..=7).contains(&s.block_light(Pos::new(x, 1, 0)))));
    for _ in 0..40 {
        s.tick();
    }
    let n = mobs(&s).len();
    assert!(n > 15, "{n}");
}

/// The End's open islands spawn endermen at any time of the overworld's day.
#[test]
fn the_end_spawns_endermen_under_its_sky() {
    for clock in [NOON, MIDNIGHT] {
        let spawns = json!({ "monster": one("minecraft:enderman", 4) });
        let mut s = world_with(data(spawns, json!({}), MONSTERS), clock, 6, |r| r.dimension = rdk_sim::Dimension::TheEnd);
        fill(&mut s, (30, 0, -16), (61, 0, 15), "end_stone");
        s.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
        for _ in 0..40 {
            s.tick();
        }
        let n = mobs(&s).iter().filter(|m| m.1 == "minecraft:enderman").count();
        assert!(n > 10, "{n} at {clock}");
    }
}

// The instance's own biomes and structures.

/// The game data alone with the spawning rules on, or `None` where it was dumped before the
/// biomes were.
fn real() -> Option<Arc<GameData>> {
    static DATA: OnceLock<Option<Arc<GameData>>> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut d = load();
        for rule in MONSTERS {
            d.settings.game_rules.insert(rule.to_string(), "true".into());
        }
        d.settings.difficulty = "easy".into();
        Some(d).filter(|d| !d.biomes.is_empty()).map(Arc::new)
    })
    .clone()
}

/// A world of the instance's biome `biome` with a player at its bottom, two ticks before creatures
/// may come.
fn real_world(d: &Arc<GameData>, dimension: Dimension, biome: &str, clock: i64, seed: u64) -> Sim {
    real_world_at(d, dimension, biome, clock, seed, dimension.kind().min_y + 1)
}

/// The same with the player at height `y`.
fn real_world_at(d: &Arc<GameData>, dimension: Dimension, biome: &str, clock: i64, seed: u64, y: i32) -> Sim {
    let mut rules = Rules::detect(d);
    rules.random_tick_speed = 0;
    rules.advance_weather = false;
    rules.advance_time = false;
    rules.natural_spawning = true;
    rules.dimension = dimension;
    assert!(rules.set_biome(d, biome), "{biome}");
    let mut s = Sim::new(d.clone(), rules);
    s.seed(seed);
    s.start_at(398, clock);
    s.add_player([0.5, y as f64, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    s
}

/// Runs `ticks` and gives each mob that came, by where it was first seen.
fn arrivals(s: &mut Sim, ticks: usize) -> Vec<(String, [f64; 3])> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for _ in 0..ticks {
        s.tick();
        out.extend(mobs(s).into_iter().filter(|m| seen.insert(m.0)).map(|(_, id, at)| (id.trim_start_matches("minecraft:").to_string(), at)));
    }
    for what in ["the game data does not", "which the simulator does not", "is not copied"] {
        assert!(s.notes().iter().all(|n| !n.what.contains(what)), "{:?}", s.notes());
    }
    out
}

/// The kinds that come to worlds made by `make`, one for each seed.
fn kinds_in(seeds: u64, ticks: usize, mut make: impl FnMut(u64) -> Sim) -> BTreeSet<String> {
    (0..seeds).flat_map(|seed| arrivals(&mut make(seed), ticks)).map(|m| m.0).collect()
}

/// All of `must` came, and nothing that is in neither list.
fn only(got: &BTreeSet<String>, must: &[&str], may: &[&str], what: &str) {
    let missing: Vec<_> = must.iter().filter(|m| !got.contains(**m)).collect();
    let strange: Vec<_> = got.iter().filter(|m| !must.contains(&m.as_str()) && !may.contains(&m.as_str())).collect();
    assert!(missing.is_empty() && strange.is_empty(), "{what}: missing {missing:?}, strange {strange:?}");
}

/// `BiomeDefaultFeatures.plainsSpawns`, `desertSpawns`, `farmAnimals` and `swampSpawns`: by night
/// the monsters, by day the animals. A zombie rides each zombie horse
/// (`ZombieHorse.finalizeSpawn`), and a husk may ride a camel husk with a parched
/// (`Husk.finalizeSpawn`). Animals on grass come by night too, as only the light the sky could
/// give counts (`Animal.isBrightEnoughToSpawn`).
#[test]
fn the_games_overworld_biomes_spawn_their_own() {
    let Some(d) = real() else { return };
    let come = |biome: &str, floor: &str, clock: i64| {
        kinds_in(if clock == NOON { 10 } else { 20 }, 6, |seed| {
            let mut s = real_world(&d, Dimension::Overworld, biome, clock, seed);
            fill(&mut s, (32, FLOOR, -32), (95, FLOOR, 31), floor);
            s
        })
    };
    let grass = "grass_block[snowy=false]";
    let common = ["spider", "zombie", "zombie_villager", "skeleton", "creeper", "enderman", "witch"];
    let farm = ["sheep", "pig", "chicken", "cow"];

    only(&come("plains", grass, MIDNIGHT), &[&common[..], &["zombie_horse"]].concat(), &[&farm[..], &["slime", "horse", "donkey"]].concat(), "plains by night");
    // Slimes in their chunks mind no light.
    only(&come("plains", grass, NOON), &[&farm[..], &["horse"]].concat(), &["donkey", "slime"], "plains by day");
    only(&come("desert", "sand", MIDNIGHT), &["spider", "zombie", "skeleton", "creeper", "enderman", "witch", "husk", "parched", "camel_husk"], &["zombie_villager", "slime", "chicken"], "desert by night");
    only(&come("desert", "sand", NOON), &["rabbit", "camel"], &["slime"], "desert by day");
    only(&come("swamp", grass, MIDNIGHT), &[&common[..], &["bogged"]].concat(), &[&farm[..], &["slime", "frog"]].concat(), "swamp by night");
    only(&come("swamp", grass, NOON), &[&farm[..], &["frog"]].concat(), &["slime"], "swamp by day");
}

/// `#allows_surface_slime_spawns`: swamps have slimes between y 50 and 70 under a full moon.
#[test]
fn slimes_come_to_the_surface_of_the_games_swamps() {
    let Some(d) = real() else { return };
    let allowed = |biome: &str| {
        let mut s = real_world(&d, Dimension::Overworld, biome, 18000, 1);
        fill(&mut s, (32, 59, 0), (32, 59, 0), "grass_block[snowy=false]");
        (0..400).filter(|_| s.spawn_rules_allow("minecraft:slime", SpawnReason::Natural, Pos::new(32, 60, 0))).count()
    };
    assert!(allowed("swamp") > 40 && allowed("mangrove_swamp") > 40);
    assert_eq!((allowed("plains"), allowed("desert")), (0, 0));
}

/// `NetherBiomes`: each biome's own on its floor, and striders in lava. A zombified piglin may
/// ride a strider, and a baby one a chicken (`Zombie.finalizeSpawn`).
#[test]
fn the_games_nether_biomes_spawn_their_own() {
    let Some(d) = real() else { return };
    for (biome, floor, must, may) in [
        ("nether_wastes", "netherrack", &["ghast", "zombified_piglin", "piglin", "strider"][..], &["magma_cube", "enderman", "chicken"][..]),
        ("soul_sand_valley", "soul_sand", &["skeleton", "ghast", "strider"], &["enderman", "zombified_piglin", "chicken"]),
        ("crimson_forest", "crimson_nylium", &["zombified_piglin", "hoglin", "piglin", "strider"], &["chicken"]),
        ("warped_forest", "warped_nylium", &["enderman", "strider"], &["zombified_piglin", "chicken"]),
        ("basalt_deltas", "basalt[axis=y]", &["ghast", "magma_cube", "strider"], &["zombified_piglin", "chicken"]),
    ] {
        let got = kinds_in(16, 8, |seed| {
            let mut s = real_world(&d, Dimension::TheNether, biome, NOON, seed);
            fill(&mut s, (32, 0, -32), (79, 0, 31), floor);
            fill(&mut s, (80, 0, -32), (95, 0, 31), "bedrock");
            fill(&mut s, (80, 1, -32), (95, 1, 31), "lava[level=0]");
            s
        });
        only(&got, must, may, biome);
    }
}

/// `Structures.FORTRESS` as the instance has it: its list on nether bricks anywhere in its box
/// and on other floors in its pieces, the biome's elsewhere.
#[test]
fn the_games_fortress_spawns_its_own() {
    let Some(d) = real() else { return };
    let (mut fortress, mut wastes) = (BTreeSet::new(), BTreeSet::new());
    for seed in 0..16 {
        let mut s = real_world(&d, Dimension::TheNether, "nether_wastes", NOON, seed);
        fill(&mut s, (32, 0, -32), (47, 0, 31), "nether_bricks");
        fill(&mut s, (48, 0, -32), (95, 0, 31), "netherrack");
        let piece = |a: (i32, i32), b: (i32, i32)| Area::new(Pos::new(a.0, 0, a.1), Pos::new(b.0, 20, b.1));
        assert!(s.add_generated_structure("fortress", vec![piece((32, -32), (33, -31)), piece((48, -32), (63, 31))]));
        for (id, at) in arrivals(&mut s, 8) {
            if at[0] < 62.0 {
                fortress.insert(id);
            } else if at[0] > 66.0 {
                wastes.insert(id);
            }
        }
    }
    only(&fortress, &["blaze", "zombified_piglin", "wither_skeleton", "skeleton", "magma_cube"], &["chicken"], "fortress");
    only(&wastes, &["ghast", "zombified_piglin", "piglin"], &["magma_cube", "enderman", "chicken"], "wastes");
}

/// `Structures.OCEAN_MONUMENT` as the instance has it: guardians in place of the ocean's monsters,
/// neither glow squid nor axolotl, and the ocean's other swimmers as before.
#[test]
fn the_games_monument_spawns_guardians() {
    let Some(d) = real() else { return };
    let come = |monument: bool, deep: bool| {
        kinds_in(3, 160, |seed| {
            let (bottom, top) = if deep { (-50, -30) } else { (42, 62) };
            // Fish come within 64 blocks of the player.
            let mut s = real_world_at(&d, Dimension::Overworld, "deep_ocean", MIDNIGHT, seed, top);
            fill(&mut s, (32, bottom - 1, -16), (63, top, 15), "stone");
            fill(&mut s, (33, bottom, -15), (62, top, 14), "water[level=0]");
            if deep {
                fill(&mut s, (32, top + 1, -16), (63, top + 1, 15), "stone");
            }
            if monument {
                // One piece in a corner and one in the other: its whole box counts.
                let corner = |x, y, z| Area::new(Pos::new(x, y, z), Pos::new(x, y, z));
                assert!(s.add_generated_structure("monument", vec![corner(32, bottom - 1, -16), corner(63, top + 2, 15)]));
            }
            s
        })
    };
    let swimmers = ["squid", "dolphin", "nautilus", "cod"];
    // What stands on the pool's rim and lid is the overworld's.
    let ashore = ["spider", "zombie", "zombie_villager", "skeleton", "creeper", "slime", "enderman", "witch", "drowned"];
    only(&come(false, false), &swimmers, &ashore, "ocean");
    only(&come(true, false), &[&swimmers[..], &["guardian"]].concat(), &[], "monument");
    only(&come(false, true), &["glow_squid"], &ashore, "deep water");
    only(&come(true, true), &["guardian"], &[], "deep in a monument");
}

/// The structures packs add or change, as their `spawn_overrides` have them: a keep on nether
/// bricks is no fortress, so only its pieces count, an outpost's box is grown by 12, an empty list lets nothing come, and
/// cats in a hut of `#cats_spawn_as_black` are black.
#[test]
fn the_packs_structures_spawn_their_own() {
    let Some(d) = real() else { return };
    let has = |id: &str| d.structures.iter().any(|s| s.0 == id);
    let here = |dimension: Dimension, biome: &str, id: &str, floor: &str, pieces: &[((i32, i32), (i32, i32))], seed: u64| {
        let mut s = real_world(&d, dimension, biome, MIDNIGHT, seed);
        let y = s.dimension_type().min_y;
        fill(&mut s, (36, y, -12), (59, y, 11), floor);
        let area = |&((ax, az), (bx, bz)): &((i32, i32), (i32, i32))| Area::new(Pos::new(ax, y, az), Pos::new(bx, y + 20, bz));
        assert!(s.add_generated_structure(id, pieces.iter().map(area).collect()));
        assert_eq!(s.generated_structures()[0].id, id);
        s
    };
    let whole = &[((36, -12), (59, 11))][..];
    let nether = Dimension::TheNether;
    if has("nova_structures:nether_keep") {
        let keep = |pieces: &[((i32, i32), (i32, i32))]| {
            kinds_in(16, 8, |n| here(nether, "nether_wastes", "nova_structures:nether_keep", "nether_bricks", pieces, n))
        };
        only(&keep(whole), &["blaze", "wither_skeleton", "skeleton", "magma_cube"], &["zombified_piglin", "ghast", "chicken"], "nether keep");
        // Two pieces past the corners: the bricks between are in its box, but in no piece.
        let corners = keep(&[((34, -14), (34, -14)), ((61, 13), (61, 13))]);
        only(&corners, &["zombified_piglin", "piglin"], &["ghast", "magma_cube", "enderman", "chicken"], "around a nether keep");
    }
    if has("nova_structures:piglin_donjon") {
        let got = kinds_in(4, 20, |n| here(nether, "nether_wastes", "nova_structures:piglin_donjon", "netherrack", whole, n));
        only(&got, &[], &[], "piglin donjon");
    }
    if has("nova_structures:end_castle") {
        // `PathfinderMob.checkSpawnRules`: the End's sky is bright, so an endermite comes only
        // under a roof; to an enderman any place is as good (`EnderMan.getWalkTargetValue`).
        let castle = |roof: bool| {
            kinds_in(8, 8, |n| {
                let mut s = here(Dimension::TheEnd, "the_end", "nova_structures:end_castle", "end_stone", whole, n);
                if roof {
                    fill(&mut s, (36, 4, -12), (59, 4, 11), "end_stone");
                }
                s
            })
        };
        only(&castle(false), &["phantom", "enderman"], &[], "end castle in the open");
        only(&castle(true), &["phantom", "enderman", "endermite"], &[], "end castle");
    }
    if has("ctov:pillager_outpost_desert") {
        let middle = &[((48, 0), (48, 0))][..];
        let got = kinds_in(4, 20, |n| here(Dimension::Overworld, "desert", "ctov:pillager_outpost_desert", "sand", middle, n));
        only(&got, &["pillager"], &[], "desert outpost");
    }
    if has("nova_structures:dappled_witch_hut") {
        let mut cats = 0;
        for seed in 0..8 {
            let hut = "nova_structures:dappled_witch_hut";
            let mut s = here(Dimension::Overworld, "dappled_forest", hut, "grass_block[snowy=false]", whole, seed);
            let got: BTreeSet<_> = arrivals(&mut s, 8).into_iter().map(|m| m.0).collect();
            only(&got, &["witch"], &["cat"], hut);
            for (uid, id, _) in mobs(&s) {
                if id == "minecraft:cat" {
                    assert_eq!(rdk_sim::mob::kinds::feline_ext(&s, uid).unwrap().variant, "minecraft:all_black");
                    cats += 1;
                }
            }
        }
        assert!(cats > 0);
    }
}

/// Every structure of the instance is found by its id, and every mob a biome or structure lists
/// is one the simulator makes.
#[test]
#[ignore = "26.4.1: the frostbite is not copied"]
fn everything_the_game_data_spawns_is_known() {
    let Some(d) = real() else { return };
    let mut types = BTreeSet::new();
    let mut lists: Vec<&Value> = Vec::new();
    for b in d.biomes.values() {
        lists.extend(b["attributes"]["minecraft:gameplay/natural_mob_spawns"]["argument"]["spawns_by_category"].as_object().unwrap().values());
    }
    for (_, s) in &d.structures {
        lists.extend(s["spawn_overrides"].as_object().unwrap().values().map(|o| &o["spawns"]));
    }
    for e in lists.iter().flat_map(|l| l.as_array().unwrap()) {
        types.insert(e["type"].as_str().unwrap().to_string());
    }
    assert!(types.len() > 50, "{types:?}");
    let mut s = real_world(&d, Dimension::Overworld, "plains", NOON, 1);
    for id in &types {
        assert_ne!(MobCategory::of(id), MobCategory::Misc, "{id}");
        let opts = MobOptions { reason: None, ..Default::default() };
        assert!(s.summon_mob(id, [30.5, ON as f64, 0.5], &opts).is_some(), "{id}");
    }
    for (id, _) in &d.structures {
        s.add_generated_structure(id, vec![Area::new(Pos::new(0, 0, 0), Pos::new(1, 1, 1))]);
    }
    assert_eq!(s.generated_structures().len(), d.structures.len());
    assert!(s.notes().iter().all(|n| !n.what.contains("does not have the structure")));
}
