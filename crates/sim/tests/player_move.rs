//! A player entity stepping as its client reports (`handleMovePlayer`): plates, walls and falls.
//! Expected values are read from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::{EntityKind, PlayerOptions, Rules, Sim, Slot, UseResult};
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

/// `updateFallFlying`: every 20 ticks of gliding wear the elytra by one, a rocket used in the air
/// goes along with the player, and landing ends it.
#[test]
fn a_player_glides_with_an_elytra() {
    let (mut sim, p) = sim();
    assert!(!sim.player_start_gliding(p));
    sim.move_player(p, [0.5, 40.0, 0.5]);
    assert!(!sim.player_start_gliding(p), "without an elytra");
    let elytra = sim.held("elytra");
    sim.living_by_id_mut(p).unwrap().equipment[Slot::Chest as usize] = Some(elytra);
    assert!(sim.player_start_gliding(p));
    let worn = |sim: &Sim| damage_value(sim.living_by_id(p).unwrap().item(Slot::Chest).unwrap());
    sim.run(19);
    assert_eq!(worn(&sim), 0);
    sim.run(1);
    assert_eq!(worn(&sim), 1);
    let rocket = sim.held("firework_rocket");
    sim.set_player_inventory_slot(p, 0, Some(rocket));
    assert_eq!(sim.player_use_item(p, Slot::MainHand), UseResult::Success);
    sim.run(1);
    let at = sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Firework { .. })).expect("a rocket").pos;
    assert_eq!(at[1], 40.0);
    sim.move_player(p, [0.5, 1.0, 0.5]);
    sim.run(1);
    sim.set_player_inventory_slot(p, 0, Some(sim.held("firework_rocket")));
    assert_eq!(sim.player_use_item(p, Slot::MainHand), UseResult::Pass);
}

fn state(sim: &mut Sim, p: u64) -> &mut rdk_sim::PlayerState {
    sim.player_by_id_mut(p).unwrap()
}

fn vel(sim: &Sim, p: u64) -> [f64; 3] {
    sim.entities().iter().find(|e| e.uid == p).unwrap().vel
}

/// `teleport` after a refused step: the fire on the way to the wall burns nothing, and the speed
/// of the jump is gone.
#[test]
fn a_step_taken_back_leaves_nothing_behind() {
    let burns = |wall: bool| {
        let (mut sim, p) = sim();
        put(&mut sim, Pos::new(1, 1, 0), "fire[age=0,east=false,north=false,south=false,up=false,west=false]");
        if wall {
            put(&mut sim, Pos::new(2, 1, 0), "stone");
            put(&mut sim, Pos::new(2, 2, 0), "stone");
        }
        assert_eq!(sim.walk_player(p, [2.5, 1.2, 0.5], false), !wall);
        let left = vel(&sim, p);
        sim.run(1);
        (sim.living_by_id(p).unwrap().health < 20.0, left)
    };
    let (burnt, speed) = burns(false);
    assert!(burnt && speed[1] > 0.4, "{burnt} {speed:?}");
    assert_eq!(burns(true), (false, [0.0; 3]));
}

/// `containsInvalidValues` refuses what is no number, and `clampHorizontal` keeps the rest within
/// thirty million blocks.
#[test]
fn a_step_to_nowhere_is_refused() {
    let (mut sim, p) = sim();
    assert!(!sim.walk_player(p, [f64::NAN, 1.0, 0.5], true));
    assert!(!sim.walk_player(p, [0.5, f64::INFINITY, 0.5], true));
    assert_eq!(pos(&sim, p), [0.5, 1.0, 0.5]);
}

/// `LivingEntity.jumpFromGround`: a sprinter jumps 0.2 forwards, and `ServerPlayer`'s tires it by
/// 0.2 rather than 0.05.
#[test]
fn a_sprinting_player_jumps_forwards() {
    for (sprints, forwards, tired) in [(false, 0.0, 0.05f32), (true, 0.2, 0.2)] {
        let (mut sim, p) = sim();
        sim.set_player_rotation(p, -90.0, 0.0);
        state(&mut sim, p).sprinting = sprints;
        assert!(sim.walk_player(p, [0.5, 1.42, 0.5], false));
        let v = vel(&sim, p);
        assert!((v[0] - forwards).abs() < 1.0e-6, "{v:?}");
        assert!((state(&mut sim, p).food.exhaustion - tired).abs() < 1.0e-6);
    }
}

/// `checkMovementStatistics`: a block sprinted costs 0.1 of exhaustion, one through water 0.01
/// and one walked nothing.
#[test]
fn sprinting_and_swimming_tire_a_player() {
    for (sprints, wet, tired) in [(false, false, 0.0), (true, false, 0.1f32), (true, true, 0.01)] {
        let (mut sim, p) = sim();
        if wet {
            for x in -1..=3 {
                put(&mut sim, Pos::new(x, 1, 0), "water[level=0]");
            }
            sim.run(1);
        }
        state(&mut sim, p).sprinting = sprints;
        let before = state(&mut sim, p).food.exhaustion;
        let from = pos(&sim, p);
        assert!(sim.walk_player(p, [from[0] + 1.0, from[1], from[2]], true));
        let cost = state(&mut sim, p).food.exhaustion - before;
        assert!((cost - tired).abs() < 1.0e-6, "{sprints} {wet}: {cost}");
    }
}

/// `Projectile.shootFromRotation` adds `getKnownMovement`, which lasts until the client has sent
/// a tick without a step (`handleClientTickEnd`).
#[test]
fn a_thrown_item_takes_the_players_step_along() {
    let thrown = |step: f64, rests: u64| {
        let (mut sim, p) = sim();
        sim.set_player_rotation(p, -90.0, 0.0);
        let ball = sim.held("snowball");
        sim.set_player_inventory_slot(p, 0, Some(ball));
        assert!(sim.walk_player(p, [0.5, 1.0, 0.5 + step], true));
        sim.run(1 + rests);
        assert_eq!(sim.player_use_item(p, Slot::MainHand), UseResult::Success);
        sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Thrown { .. })).expect("a ball").vel[2]
    };
    for (rests, carried) in [(0, 0.25), (1, 0.0)] {
        let more = thrown(0.25, rests) - thrown(0.0, rests);
        assert!((more - carried).abs() < 1.0e-9, "{rests}: {more}");
    }
}

/// `Entity.spawnSprintParticle` in `baseTick`: a sprinter on dry ground draws the place of its dust.
#[test]
fn a_sprinter_kicks_up_dust() {
    for (block, wet, draws) in [("stone", false, 2), ("barrier", false, 0), ("stone", true, 0)] {
        let after = |sprints: bool| {
            let (mut sim, p) = sim();
            put(&mut sim, Pos::new(0, 0, 0), block);
            if wet {
                put(&mut sim, Pos::new(0, 1, 0), "water[level=0]");
            }
            sim.run(2);
            state(&mut sim, p).sprinting = sprints;
            sim.run(1);
            sim.entity_random(p).unwrap()
        };
        let mut still = after(false);
        for _ in 0..draws {
            still.next_double();
        }
        assert_eq!(after(true).next_long(), still.next_long(), "{block} {wet}");
    }
}
