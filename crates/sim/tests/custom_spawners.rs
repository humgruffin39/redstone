//! The overworld's custom spawners: `PhantomSpawner`, `PatrolSpawner`, `CatSpawner`,
//! `VillageSiege` and `WanderingTraderSpawner`. Expected draws and outcomes are worked out from
//! the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Pos};
use rdk_sim::{LegacyRandom, PlayerOptions, PoiType, Rules, Sim};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Noon and midnight of the sixth day, past the first 120000 ticks, when no patrol comes.
const NOON: i64 = 5 * 24000 + 6000;
const MIDNIGHT: i64 = 5 * 24000 + 18000;

/// Game data with the biome `minecraft:test`, in which nothing spawns by itself, and with the
/// game rules `on` true and the other spawning rules false; `hard` in `on` is the difficulty.
fn data(on: &[&str]) -> Arc<GameData> {
    static MADE: Mutex<BTreeMap<String, Arc<GameData>>> = Mutex::new(BTreeMap::new());
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    made.entry(format!("{on:?}"))
        .or_insert_with(|| {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
            let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
            let mut d = GameData::from_json(&text).expect("game data");
            d.biomes.insert("minecraft:test".into(), json!({ "has_precipitation": false, "temperature": 0.8 }));
            let no_patrol = json!({ "minecraft:gameplay/can_pillager_patrol_spawn": false });
            d.biomes.insert("minecraft:mushroom_fields".into(), json!({ "attributes": no_patrol }));
            let tags = [("minecraft:without_wandering_trader_spawns", "minecraft:the_void")];
            let tags = tags.map(|(t, b)| (t.to_string(), vec![b.to_string()]));
            d.registry_tags.insert("minecraft:worldgen/biome".into(), tags.into_iter().collect());
            for rule in ["spawn_mobs", "spawn_monsters", "spawn_phantoms", "spawn_patrols", "spawn_wandering_traders"] {
                d.settings.game_rules.insert(rule.into(), on.contains(&rule).to_string());
            }
            if on.contains(&"hard") {
                d.settings.difficulty = "hard".into();
            }
            Arc::new(d)
        })
        .clone()
}

/// A world on a stone floor from -64 to 64 at y 70, with a player on its middle.
fn world(on: &[&str], biome: &str, clock: i64, seed: u64) -> (Sim, u64) {
    let d = data(on);
    let mut rules = Rules::detect(&d);
    rules.random_tick_speed = 0;
    rules.advance_weather = false;
    rules.advance_time = false;
    rules.natural_spawning = true;
    rules.set_biome(&d, biome);
    let mut s = Sim::new(d, rules);
    s.seed(seed);
    s.start_at(1, clock);
    let stone = s.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -64..=64 {
        for z in -64..=64 {
            s.put(Pos::new(x, 70, z), stone);
        }
    }
    let p = s.add_player([0.5, 71.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    (s, p)
}

/// The living mobs of type `id`: entity id and where.
fn of(s: &Sim, id: &str) -> Vec<(u64, [f64; 3])> {
    let alive = s.entities().iter().filter(|e| e.alive);
    alive
        .filter(|e| s.living_by_id(e.uid).is_some_and(|l| l.type_id() == id))
        .map(|e| (e.uid, e.pos))
        .collect()
}

/// `PhantomSpawner`: at 72000 ticks since rest `nextInt(value) >= 72000` never holds; far past
/// it, it nearly always does, and the phantoms come 20 to 34 above the player and up to 10 aside.
/// Sleeping or dying starts the count again.
#[test]
fn phantoms_come_for_the_sleepless() {
    let on = &["spawn_mobs", "spawn_monsters", "spawn_phantoms"];
    let run = |rest: i32| {
        let mut came = Vec::new();
        for seed in 0..12 {
            let (mut s, p) = world(on, "test", MIDNIGHT + 1, seed);
            assert!(s.set_player_time_since_rest(p, rest));
            s.tick();
            assert_eq!(s.player_by_id_mut(p).unwrap().time_since_rest, rest + 1);
            came.push(of(&s, "minecraft:phantom"));
        }
        came
    };
    assert!(run(71990).iter().all(|c| c.is_empty()));
    let came = run(1_000_000_000);
    // `isHarderThan(nextFloat() * 3)`: the difficulty is easy, at least 0.75, so a quarter or
    // more pass.
    assert!(came.iter().any(|c| !c.is_empty()), "{came:?}");
    for (_, at) in came.iter().flatten() {
        assert!((90.0..107.0).contains(&at[1]) && at[0].abs() < 12.0 && at[2].abs() < 12.0, "{at:?}");
    }
    // `1 + nextInt(difficulty + 1)`: one or two on easy.
    assert!(came.iter().all(|c| c.len() <= 2));
}

/// The phantom's draws in order, from `PhantomSpawner.tick`, on the level's generator after the
/// spawning chunks' and before the cat's.
#[test]
fn a_new_phantom_delay_is_drawn_at_the_first_tick() {
    let on = &["spawn_mobs", "spawn_monsters", "spawn_phantoms"];
    let (mut a, _) = world(on, "test", NOON, 4);
    let (mut b, _) = world(&["spawn_mobs", "spawn_monsters"], "test", NOON, 4);
    a.tick();
    b.tick();
    // By day only the delay is drawn: `nextInt(60)`, one step of the generator more.
    let next = |s: &Sim| s.level_random();
    let mut after = Vec::new();
    let mut r: LegacyRandom = next(&b);
    for _ in 0..8 {
        after.push(r.clone().next_long());
        r.next_int(1 << 20);
    }
    assert_eq!(after.iter().position(|l| *l == next(&a).next_long()), Some(1));
}

/// Each delay is `(60 + nextInt(60)) * 20` ticks: phantoms come only at ticks a multiple of 20
/// after the last draw, and the second draw is 1200 to 2380 ticks after the count began.
#[test]
fn phantoms_wait_one_to_two_minutes() {
    let on = &["spawn_mobs", "spawn_monsters", "spawn_phantoms", "hard"];
    let mut second = Vec::new();
    for seed in 0..4 {
        let (mut s, p) = world(on, "test", MIDNIGHT + 1, seed);
        assert!(s.set_player_time_since_rest(p, 1_000_000_000));
        let mut seen = std::collections::BTreeSet::new();
        for t in 1..=2380 {
            s.tick();
            let new = of(&s, "minecraft:phantom").into_iter().filter(|m| seen.insert(m.0)).count();
            if new > 0 && t > 1 {
                second.push(t);
                break;
            }
        }
    }
    // On hard at least three draws in four bring some.
    assert!(second.len() >= 2, "{second:?}");
    assert!(second.iter().all(|t| t % 20 == 0 && *t >= 1200), "{second:?}");
    assert!(second.iter().any(|t| *t != second[0]), "{second:?}");
}

/// `PatrolSpawner`: by day, one time in five when the timer ends, `ceil(effective difficulty) + 1`
/// pillagers with one leader, on the ground 24 to 47 blocks away on each axis (the later ones up
/// to 4 further a step). None in the first 120000 ticks, at night or in the mushroom fields.
#[test]
fn patrols_come_by_day() {
    let on = &["spawn_mobs", "spawn_monsters", "spawn_patrols"];
    let run = |biome: &str, clock: i64| {
        let mut out = Vec::new();
        for seed in 0..40 {
            let (mut s, _) = world(on, biome, clock, seed);
            s.tick();
            let all = of(&s, "minecraft:pillager");
            if !all.is_empty() {
                let leaders = all.iter().filter(|(u, _)| s.raider(s.entity_index(*u).unwrap()).unwrap().patrol_leader).count();
                assert_eq!(leaders, 1);
                assert!(all.iter().all(|(u, _)| s.raider(s.entity_index(*u).unwrap()).unwrap().patrolling));
                out.push(all.into_iter().map(|a| a.1).collect::<Vec<_>>());
            }
        }
        out
    };
    let came = run("test", NOON);
    assert!((2..=16).contains(&came.len()), "{} of 40", came.len());
    for patrol in &came {
        // Easy: an effective difficulty of 0.75 to 1.5, so two or three.
        assert!((2..=3).contains(&patrol.len()), "{patrol:?}");
        for (k, at) in patrol.iter().enumerate() {
            let most = 47.0 + 4.0 * k as f64 + 1.0;
            let least = 24.0 - 4.0 * k as f64 - 1.0;
            assert!((least..most).contains(&at[0].abs()) && (least..most).contains(&at[2].abs()), "{at:?}");
            assert!((70.9..71.1).contains(&at[1]));
        }
    }
    assert!(run("test", 119_000 - 119_000 % 24000 + 6000).is_empty());
    assert!(run("test", MIDNIGHT + 1).is_empty());
    assert!(run("mushroom_fields", NOON).is_empty());
}

/// `CatSpawner.spawnInHut`: a persistent cat in a swamp hut's piece that has none within 16.
#[test]
fn a_swamp_hut_gets_one_cat() {
    let mut came = 0;
    for seed in 0..10 {
        let (mut s, _) = world(&["spawn_mobs"], "test", NOON, seed);
        assert!(s.add_generated_structure("swamp_hut", vec![Area::new(Pos::new(-40, 70, -40), Pos::new(40, 78, 40))]));
        s.tick();
        let cats = of(&s, "minecraft:cat");
        assert_eq!(cats.len(), 1);
        let (cat, at) = cats[0];
        assert!(s.mob_by_id(cat).unwrap().persistent);
        assert!((7.0..32.5).contains(&at[0].abs()) && (7.0..32.5).contains(&at[2].abs()), "{at:?}");
        came += 1;
    }
    assert_eq!(came, 10);
    let (mut s, _) = world(&["spawn_mobs"], "test", NOON, 1);
    s.tick();
    assert!(of(&s, "minecraft:cat").is_empty(), "no hut and no village");
}

/// Beds with their heads claimed about the middle of the world.
fn village(s: &mut Sim, beds: i32) {
    for k in 0..beds {
        let head = Pos::new(2 + 2 * k, 71, 2);
        for (at, part) in [(head, "head"), (Pos::new(head.x, 71, 3), "foot")] {
            let bed = BlockState::parse(&format!("red_bed[facing=north,part={part},occupied=false]")).unwrap();
            let bed = s.data().id_of(&bed).unwrap();
            s.put(at, bed);
        }
        assert_eq!(s.poi_take(|k| k == PoiType::Home, |_, _, p| p == head, head, 4), Some(head));
    }
}

/// `CatSpawner.spawnInVillage`: with more than four claimed beds within 48; the cat may despawn.
#[test]
fn a_village_with_five_beds_gets_cats() {
    let cats = |beds: i32| {
        let (mut s, _) = world(&["spawn_mobs"], "test", NOON, 3);
        village(&mut s, beds);
        s.tick();
        of(&s, "minecraft:cat").iter().map(|c| s.mob_by_id(c.0).unwrap().persistent).collect::<Vec<_>>()
    };
    assert!(cats(4).is_empty());
    assert_eq!(cats(5), [false]);
}

/// `VillageSiege`: at 18000 one night in ten turns into a siege: a zombie every third tick, up to
/// twenty tries, in the village.
#[test]
fn zombies_besiege_a_village_at_midnight() {
    let mut sieges = 0;
    for seed in 0..40 {
        let (mut s, _) = world(&["spawn_mobs", "spawn_monsters"], "test", MIDNIGHT - 1, seed);
        village(&mut s, 1);
        // The clock stands still: one tick at the marker, then on.
        s.set_clock(MIDNIGHT);
        s.tick();
        s.set_clock(MIDNIGHT + 1);
        let first = of(&s, "minecraft:zombie").len() + of(&s, "minecraft:zombie_villager").len();
        for _ in 0..70 {
            s.tick();
        }
        let n = of(&s, "minecraft:zombie").len();
        if n > 0 {
            sieges += 1;
            assert!(first <= 1);
            assert!((5..=20).contains(&n), "{n}");
        }
    }
    assert!((1..=10).contains(&sieges), "{sieges} of 40");
}

/// `WanderingTraderSpawner`: every 1200 ticks the saved delay falls by 1200; at 0 it is 24000
/// again and the chance grows by 25 up to 75, unless a trader comes. The trader comes with two
/// llamas on leads, leaves after 48000 ticks and is drawn on a generator of its own.
#[test]
fn a_wandering_trader_comes_in_time() {
    let on = &["spawn_mobs", "spawn_wandering_traders"];
    // Seeds with and without the one-in-ten draw.
    for (seed, comes) in [(0, false), (41, true)] {
        let (mut s, _) = world(on, "test", NOON, seed);
        s.set_wandering_trader_data(1200, 75);
        for _ in 0..1199 {
            s.tick();
        }
        assert_eq!(s.wandering_trader_data(), (1200, 75));
        s.tick();
        assert_eq!(s.wandering_trader_data(), (24000, if comes { 25 } else { 75 }));
        let traders = of(&s, "minecraft:wandering_trader");
        assert_eq!(traders.len(), comes as usize);
        for (trader, at) in traders {
            assert!(at[0].abs() < 49.5 && at[2].abs() < 49.5);
            // 48000, less the tick it has had.
            assert_eq!(s.trader_by_id(trader).unwrap().despawn_delay, 47999);
            let llamas = of(&s, "minecraft:trader_llama");
            assert_eq!(llamas.len(), 2);
            assert!(llamas.iter().all(|l| s.leash_holder_of(l.0) == Some(trader)));
        }
    }
}
