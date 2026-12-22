//! A player entity stepping as its client reports (`handleMovePlayer`): plates, walls and falls.
//! Expected values are read from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{PlayerOptions, Rules, Sim};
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

fn put(sim: &mut Sim, at: Pos, text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(at, s);
}

/// A player at (0.5, 1, 0.5) on a stone floor.
fn sim() -> (Sim, u64) {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, Pos::new(x, 0, z), "stone");
        }
    }
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(1);
    (sim, p)
}

fn pos(sim: &Sim, p: u64) -> [f64; 3] {
    sim.entities().iter().find(|e| e.uid == p).unwrap().pos
}

/// A step onto a pressure plate presses it.
#[test]
fn a_player_walks_onto_a_pressure_plate() {
    let (mut sim, p) = sim();
    let plate = Pos::new(1, 1, 0);
    put(&mut sim, plate, "stone_pressure_plate");
    for x in [0.7, 0.9, 1.1] {
        assert!(sim.walk_player(p, [x, 1.0, 0.5], true));
        sim.run(1);
    }
    assert_eq!(sim.data().get(sim.get(plate), "powered"), Some("true"));
}

/// A step into a wall is taken back.
#[test]
fn a_player_cannot_step_into_a_wall() {
    let (mut sim, p) = sim();
    put(&mut sim, Pos::new(1, 1, 0), "stone");
    assert!(!sim.walk_player(p, [1.5, 1.0, 0.5], true));
    assert_eq!(pos(&sim, p), [0.5, 1.0, 0.5]);
    assert!(sim.walk_player(p, [0.5, 1.0, 1.0], true));
    assert_eq!(pos(&sim, p), [0.5, 1.0, 1.0]);
}

/// `calculateFallDamage`: ten blocks down take 10 less the safe 3.
#[test]
fn a_player_is_hurt_by_a_fall() {
    let (mut sim, p) = sim();
    sim.move_player(p, [0.5, 11.0, 0.5]);
    let mut y = 11.0;
    while y > 1.0 {
        y -= 0.5;
        assert!(sim.walk_player(p, [0.5, y, 0.5], y == 1.0));
        sim.run(1);
    }
    assert_eq!(sim.living_by_id(p).unwrap().health, 13.0);
}
