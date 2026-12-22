//! How entities move against shapes, and what pushes them. Expected values are worked out from
//! the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{LivingOptions, MobOptions, PlayerOptions, Rules, Sim};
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

fn put(sim: &mut Sim, at: (i32, i32, i32), block: &str) {
    let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

/// A sim with a stone floor from -8 to 8 at y 0 and no random ticks.
fn floor() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, (x, 0, z), "stone");
        }
    }
    sim
}

fn pos(sim: &Sim, uid: u64) -> [f64; 3] {
    sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
}

/// Snow of seven layers collides up to 0.75 high, which `Shapes.create` puts on a grid of
/// quarters. What is stuck in it falls to the next quarter, not through to the floor.
#[test]
fn what_is_stuck_in_a_block_rests_on_the_grid_inside_it() {
    let mut sim = floor();
    put(&mut sim, (0, 1, 0), "snow[layers=7]");
    put(&mut sim, (4, 1, 0), "snow[layers=7]");
    let m = sim.summon_living("mannequin", [4.5, 1.3, 0.5], &LivingOptions::default()).unwrap();
    sim.summon_tnt([0.5, 1.3, 0.5], [0.0; 3], 80, 5000);
    sim.run(10);
    assert_eq!(pos(&sim, 5000)[1], 1.25);
    assert_eq!(pos(&sim, m)[1], 1.25);
}

/// `Block.pushEntitiesUp` collides a block down from a block higher. A zombie with only its head
/// in the farmland that turns to dirt is below the shape already and stays where it is.
#[test]
fn a_block_growing_over_a_head_does_not_lift_its_owner() {
    let mut sim = floor();
    put(&mut sim, (0, 2, 0), "farmland[moisture=0]");
    let z = sim.summon_mob("zombie", [0.5, 1.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
    let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    sim.set(Pos::new(0, 3, 0), stone);
    sim.run(3);
    assert_eq!(sim.data().name(sim.get(Pos::new(0, 2, 0))), "dirt");
    assert_eq!(pos(&sim, z)[1], 1.0);
}

/// `Creaking.push` does nothing while it may not move, so the minecart it touches is pushed away
/// and does not push it.
#[test]
fn a_minecart_does_not_push_a_frozen_creaking() {
    let mut sim = floor();
    let c = sim.summon_mob("creaking", [0.5, 1.0, 6.5], &MobOptions::default()).unwrap();
    sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { y_rot: 0.0, ..Default::default() });
    sim.run(25);
    assert_eq!(sim.creaking_state(c).map(|s| s.1), Some(true), "looked at, it is awake");
    let at = pos(&sim, c);
    let cart = sim.summon_minecart("minecart", [at[0] + 0.7, 1.0, at[2]], [0.0; 3]).unwrap();
    sim.run(5);
    assert!(pos(&sim, cart)[0] > at[0] + 0.7, "the minecart was not pushed");
    assert_eq!(pos(&sim, c), at);
}
