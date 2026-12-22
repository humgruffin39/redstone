//! Vehicles a player steers, against `ServerGamePacketListenerImpl.handleMoveVehicle` and
//! `AbstractBoat.controlBoat`. The expected numbers follow the game's arithmetic.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{LivingOptions, MobOptions, PlayerInput, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|_| panic!("no game data at {path}; run `cargo test -p rdk-real -- --ignored` first"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A stone floor under y 1.
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        let mut t = T { sim };
        for x in -6..20 {
            for z in -6..7 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s: StateId = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn mob(&mut self, id: &str, at: [f64; 3], no_ai: bool) -> u64 {
        let living = LivingOptions { y_rot: Some(0.0), ..Default::default() };
        self.sim.summon_mob(id, at, &MobOptions { no_ai, persistent: true, living, ..Default::default() }).unwrap()
    }

    fn player(&mut self, at: [f64; 3], item: Option<&str>) -> u64 {
        let main_hand = item.map(|i| Stack { count: 2, ..self.sim.held(i) });
        self.sim.add_player(at, &PlayerOptions { main_hand, ..Default::default() })
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid && e.alive).unwrap().pos
    }

    /// A boat at `at` facing south with a player in it, a tick after it sat down.
    fn steered_boat(&mut self, at: [f64; 3]) -> (u64, u64) {
        let b = self.sim.summon_boat("oak_boat", at, 0.0).unwrap();
        let p = self.player(at, None);
        assert!(self.sim.start_riding(p, b));
        self.sim.run(1);
        (b, p)
    }
}

/// `AbstractBoat.tick` where a player's client has the say: the server neither drops nor moves
/// the boat, and takes nobody else aboard.
#[test]
fn the_server_leaves_a_steered_boat_alone() {
    let mut t = T::new();
    let (b, p) = t.steered_boat([0.5, 5.0, 0.5]);
    let cow = t.mob("cow", [1.0, 5.0, 0.5], true);
    t.sim.run(10);
    assert_eq!(t.pos(b), [0.5, 5.0, 0.5]);
    assert_eq!(t.sim.vehicle_of(cow), None);
    t.sim.stop_riding(p);
    t.sim.run(10);
    assert!(t.pos(b)[1] < 4.0);
    // Left alone beside it on the floor, a cow is taken aboard.
    let mut t = T::new();
    let b = t.sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
    let cow = t.mob("cow", [1.0, 1.0, 0.5], true);
    t.sim.run(2);
    assert_eq!(t.sim.vehicle_of(cow), Some(b));
}

/// `controlBoat` in the air, where `floatBoat` keeps nine tenths of the speed: 0.04 a tick more
/// forward, and one degree a tick more to the right at 0.005.
#[test]
fn a_player_paddles_and_turns_a_boat() {
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1.0e-6, "{a} {b}");
    let mut t = T::new();
    let (b, p) = t.steered_boat([0.5, 50.0, 0.5]);
    t.sim.set_player_input(p, PlayerInput { forward: true, ..Default::default() });
    let mut z = 0.5;
    let mut speed = 0.0;
    let mut y = 50.0;
    for n in 1..=3 {
        assert!(t.sim.paddle_boat(p));
        speed = speed * 0.9 + 0.04;
        z += speed;
        y -= 0.04 * n as f64;
        near(t.pos(b)[2], z);
        near(t.pos(b)[1], y);
        t.sim.run(1);
        near(t.pos(b)[2], z);
    }
    let (b, p) = t.steered_boat([10.5, 50.0, 0.5]);
    t.sim.set_player_input(p, PlayerInput { right: true, ..Default::default() });
    for yaw in [1.0, 2.9] {
        assert!(t.sim.paddle_boat(p));
        near(t.sim.boat_by_id(b).unwrap().y_rot as f64, yaw);
        t.sim.run(1);
    }
    let (one, two) = (1.0f64.to_radians(), 2.9f64.to_radians());
    let vx = -0.005 * one.sin();
    let x = 10.5 + vx + vx * 0.9 - 0.005 * two.sin();
    assert!((t.pos(b)[0] - x).abs() < 1.0e-5, "{} {x}", t.pos(b)[0]);
}

/// `handleMoveVehicle`: a vehicle not yet steered at the end of a tick, a leap of over ten blocks
/// and a move into a block are refused, and the vehicle stays where it was.
#[test]
fn the_server_refuses_moves_a_client_cannot_make() {
    let mut t = T::new();
    for z in -2..3 {
        for y in 1..4 {
            t.put((3, y, z), "stone");
        }
    }
    let b = t.sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
    let p = t.player([0.5, 1.0, 0.5], None);
    assert!(t.sim.start_riding(p, b));
    let at = t.pos(b);
    assert!(!t.sim.move_vehicle(p, [1.5, 1.0, 0.5], 0.0, 0.0, true));
    t.sim.run(1);
    assert!(!t.sim.move_vehicle(p, [0.5, 12.0, 0.5], 0.0, 0.0, true));
    assert!(!t.sim.move_vehicle(p, [3.5, 1.0, 0.5], 0.0, 0.0, true));
    assert_eq!(t.pos(b), at);
    assert!(t.sim.move_vehicle(p, [1.5, 1.0, 0.5], 90.0, 0.0, true));
    assert_eq!((t.pos(b), t.sim.boat_by_id(b).unwrap().y_rot), ([1.5, 1.0, 0.5], 90.0));
}

/// `doCheckFallDamage` after a move the client says landed: ten blocks down cost a pig 7.
#[test]
fn a_steered_pig_is_hurt_by_the_fall_its_client_reports() {
    let mut t = T::new();
    let pig = t.mob("pig", [0.5, 11.0, 0.5], false);
    assert!(t.sim.saddle_pig(pig));
    let p = t.player([0.5, 11.0, 0.5], Some("carrot_on_a_stick"));
    assert!(t.sim.start_riding(p, pig));
    t.sim.run(1);
    let y = t.pos(pig)[1];
    assert!(t.sim.move_vehicle(p, [0.5, 6.0, 0.5], 0.0, 0.0, false));
    assert_eq!(t.sim.living_by_id(pig).unwrap().health, 10.0);
    assert!(t.sim.move_vehicle(p, [0.5, 1.0, 0.5], 0.0, 0.0, true));
    assert_eq!((y, t.pos(pig)[1]), (11.0, 1.0));
    assert_eq!(t.sim.living_by_id(pig).unwrap().health, 3.0);
}

/// `LivingEntity.maxUpStep`: with a player steering it a pig steps over a whole block in one
/// move, though not over two.
#[test]
fn a_steered_pig_steps_over_a_whole_block() {
    for (high, crosses) in [(1, true), (2, false)] {
        let mut t = T::new();
        for x in -3..4 {
            for y in 1..=high {
                t.put((x, y, 2), "stone");
            }
        }
        let pig = t.mob("pig", [0.5, 1.0, 0.5], false);
        assert!(t.sim.saddle_pig(pig));
        let p = t.player([0.5, 1.0, 0.5], Some("carrot_on_a_stick"));
        assert!(t.sim.start_riding(p, pig));
        t.sim.run(1);
        assert!(t.sim.move_vehicle(p, [0.5, 1.0, 0.5], 0.0, 0.0, true));
        assert_eq!(t.sim.move_vehicle(p, [0.5, 1.0, 4.5], 0.0, 0.0, true), crosses, "{high} high");
        assert_eq!(t.pos(pig)[2], if crosses { 4.5 } else { 0.5 });
    }
}

/// `AbstractBoat.handleBubbleColumnEffect` acts where the boat is moved: 60 ticks over a rising
/// column, the client of the player that steers it throws it up at 0.6. In `floatBoat` the water
/// carries a resting boat's weight and leaves three quarters of its speed.
#[test]
fn a_bubble_column_throws_up_a_steered_boat() {
    let mut t = T::new();
    for x in -2..3 {
        for z in -2..3 {
            t.put((x, 0, z), "soul_sand");
            for y in 1..4 {
                t.put((x, y, z), "bubble_column[drag=false]");
            }
        }
    }
    let (b, p) = t.steered_boat([0.5, 3.6, 0.5]);
    let mut most = 0.0f64;
    for _ in 0..80 {
        let y = t.pos(b)[1];
        assert!(t.sim.paddle_boat(p));
        most = most.max(t.pos(b)[1] - y);
        t.sim.run(1);
    }
    assert!((most - 0.6 * 0.75).abs() < 1.0e-3, "{most}");
}
