//! Monster spawners with a player near (`BaseSpawner.serverTick`): the delay, the mobs tried
//! around the block, the crowd limit and custom spawn rules. Expected values are worked out from
//! the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::{EntityKind, PlayerOptions, Rules, Sim};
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

/// A room of stone from -8 to 8 with a floor at y 0 and a roof at y 6, dark inside, and a
/// spawner at (0, 1, 0) with tag `tag`.
fn room(tag: &str) -> Sim {
    let mut sim = empty_room();
    let spawner = sim.data().id_of(&BlockState::parse("spawner").unwrap()).unwrap();
    sim.put(Pos::new(0, 1, 0), spawner);
    sim.load_block_entity(Pos::new(0, 1, 0), from_snbt(tag).unwrap());
    sim
}

/// The room with no spawner in it.
fn empty_room() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -9..=9 {
        for z in -9..=9 {
            sim.put(Pos::new(x, 0, z), stone);
            sim.put(Pos::new(x, 6, z), stone);
            if x.abs() == 9 || z.abs() == 9 {
                for y in 1..6 {
                    sim.put(Pos::new(x, y, z), stone);
                }
            }
        }
    }
    sim
}

const ZOMBIES: &str = r#"{SpawnData:{entity:{id:"minecraft:zombie"}}}"#;

fn zombies(sim: &Sim) -> Vec<[f64; 3]> {
    sim.entities()
        .iter()
        .filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:zombie"))
        .map(|e| e.pos)
        .collect()
}

fn delay(sim: &Sim) -> Option<i32> {
    match sim.block_entity(Pos::new(0, 1, 0)).and_then(|b| b.nbt.clone()) {
        Some(Nbt::Compound(m)) => match m.get("Delay") {
            Some(Nbt::Short(n)) => Some(*n as i32),
            _ => None,
        },
        _ => None,
    }
}

/// The delay starts at 20 and counts down while a player is near; on the tick it is 0 the mobs
/// are tried, each at most 4 blocks off (and half a block) sideways, and a new delay from 200 to
/// 799 is drawn.
#[test]
fn a_spawner_spawns_after_its_delay_with_a_player_near() {
    let mut sim = room(ZOMBIES);
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(20);
    assert_eq!(delay(&sim), Some(0));
    assert!(zombies(&sim).is_empty());
    sim.run(1);
    let z = zombies(&sim);
    assert!((1..=4).contains(&z.len()), "{z:?}");
    for p in &z {
        assert!(p[0].abs() <= 4.5 && p[2].abs() <= 4.5, "{p:?}");
        assert!(p[1] >= 1.0 && p[1] <= 2.0, "{p:?}");
    }
    let d = delay(&sim).expect("a delay");
    assert!((200..800).contains(&d), "{d}");
}

/// A spectator is not a player near.
#[test]
fn a_spectator_does_not_wake_a_spawner() {
    let mut sim = room(ZOMBIES);
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions { spectator: true, ..Default::default() });
    sim.run(30);
    assert_eq!(delay(&sim), None);
    assert!(zombies(&sim).is_empty());
}

/// `RequiredPlayerRange` is measured from the block's centre, and must be more than the
/// distance.
#[test]
fn a_player_out_of_range_does_not_wake_a_spawner() {
    let mut sim = room(r#"{SpawnData:{entity:{id:"minecraft:zombie"}},RequiredPlayerRange:3s}"#);
    sim.add_player([3.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(30);
    assert_eq!(delay(&sim), None);
}

/// With `MaxNearbyEntities` of its type already about, the first mob made is let go and the
/// delay is drawn again.
#[test]
fn a_crowded_spawner_spawns_nothing() {
    let mut sim = room(r#"{SpawnData:{entity:{id:"minecraft:zombie"}},MaxNearbyEntities:2s,Delay:0s}"#);
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    for x in [-2.5, 2.5] {
        let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
        sim.summon_mob("minecraft:zombie", [x, 1.0, -2.5], &opts).expect("a zombie");
    }
    sim.run(1);
    assert_eq!(zombies(&sim).len(), 2);
    let d = delay(&sim).expect("a delay");
    assert!((200..800).contains(&d), "{d}");
}

/// `nearBy >= maxNearbyEntities` holds for any crowd when the limit is negative.
#[test]
fn a_negative_crowd_limit_lets_nothing_spawn() {
    let mut sim = room(r#"{SpawnData:{entity:{id:"minecraft:zombie"}},MaxNearbyEntities:-1s,Delay:0s}"#);
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(1);
    assert!(zombies(&sim).is_empty());
    assert!((200..800).contains(&delay(&sim).expect("a delay")));
}

/// Custom spawn rules take the place of the type's: with no sky light allowed above 0, the
/// open sky lets no zombie in, and with nothing spawned the delay stays at 0.
#[test]
fn custom_spawn_rules_keep_mobs_out_of_the_light() {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -9..=9 {
        for z in -9..=9 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    let spawner = data.id_of(&BlockState::parse("spawner").unwrap()).unwrap();
    sim.put(Pos::new(0, 1, 0), spawner);
    let tag = r#"{SpawnData:{entity:{id:"minecraft:zombie"},custom_spawn_rules:{sky_light_limit:0}},Delay:0s}"#;
    sim.load_block_entity(Pos::new(0, 1, 0), from_snbt(tag).unwrap());
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(3);
    // Open sky is 15, and the sky darkens by at most 11: never 0.
    assert!(zombies(&sim).is_empty());
    assert_eq!(delay(&sim), Some(0));
}

/// A spawner minecart runs the same spawner at the block it is in, here (0, 1, 0).
#[test]
fn a_spawner_minecart_spawns_with_a_player_near() {
    let mut sim = empty_room();
    let cart = sim.summon_minecart("minecraft:spawner_minecart", [0.5, 1.0, 0.5], [0.0; 3]).expect("a minecart");
    assert!(sim.set_minecart_spawner(cart, from_snbt(ZOMBIES).unwrap()));
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(20);
    assert!(zombies(&sim).is_empty());
    sim.run(1);
    let z = zombies(&sim);
    assert!((1..=4).contains(&z.len()), "{z:?}");
}

/// `EntityType.loadEntityRecursive`: what it spawns is loaded with all of its data and its
/// riders, and gets no `finalizeSpawn`.
#[test]
fn a_spawner_loads_all_of_its_mobs_data() {
    let mut sim = room(
        r#"{SpawnData:{entity:{id:"minecraft:zombie",Pos:[3.5d,1.0d,0.5d],Health:7f,CanBreakDoors:1b,
            Passengers:[{id:"minecraft:husk",Health:3f}]}},Delay:0s,SpawnCount:1s}"#,
    );
    sim.add_player([-5.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(1);
    let living = |id: &str| -> Vec<(u64, f32)> {
        let health = |e: &rdk_sim::Entity| match &e.kind {
            EntityKind::Living(l) if l.id == id && e.alive => Some((e.uid, l.health)),
            _ => None,
        };
        sim.entities().iter().filter_map(health).collect()
    };
    let (zombie, husk) = (living("minecraft:zombie"), living("minecraft:husk"));
    assert_eq!((zombie.len(), zombie[0].1), (1, 7.0));
    assert_eq!((husk.len(), husk[0].1), (1, 3.0));
    assert_eq!(sim.vehicle_of(husk[0].0), Some(zombie[0].0));
    assert!(!sim.notes().iter().any(|n| n.what.contains("type alone")));
}

/// It spawns what is no mob too, and nothing when the level already has the UUID.
#[test]
fn a_spawner_spawns_any_entity_once_for_a_uuid() {
    let count = |entity: &str| {
        let mut sim = room(&format!("{{SpawnData:{{entity:{entity}}},Delay:0s,SpawnCount:3s}}"));
        sim.add_player([-5.5, 1.0, 0.5], &PlayerOptions::default());
        sim.run(1);
        sim.entities().iter().filter(|e| e.alive && !matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:player")).count()
    };
    assert_eq!(count(r#"{id:"minecraft:tnt",Pos:[3.5d,1.0d,0.5d],fuse:50s}"#), 3);
    assert_eq!(count(r#"{id:"minecraft:tnt",Pos:[3.5d,1.0d,0.5d],fuse:50s,UUID:[I;1,2,3,4]}"#), 1);
}

/// A spawner placed without a tag has no potentials, so an egg used on it draws nothing: the
/// zombies come where they do for one whose next mob is known already.
#[test]
fn an_egg_on_a_new_spawner_draws_nothing() {
    let spawned = |tag: Option<&str>| {
        let mut sim = tag.map_or_else(empty_room, room);
        let at = Pos::new(0, 1, 0);
        if tag.is_none() {
            let spawner = sim.data().id_of(&BlockState::parse("spawner").unwrap()).unwrap();
            sim.put(at, spawner);
        }
        let egg = sim.held("zombie_spawn_egg");
        let p = sim.add_player([-1.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(egg), creative: true, ..Default::default() });
        sim.player_use_item_on(p, rdk_sim::Slot::MainHand, at, rdk_core::Dir::West, [0.0, 1.5, 0.5]);
        for _ in 0..40 {
            sim.run(1);
            if !zombies(&sim).is_empty() {
                return zombies(&sim);
            }
        }
        panic!("nothing spawned");
    };
    assert_eq!(spawned(None), spawned(Some(r#"{SpawnData:{entity:{id:"minecraft:pig"}}}"#)));
}
