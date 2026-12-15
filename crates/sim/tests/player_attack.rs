//! A player hitting mobs (`Player.attack`): the attack strength and its ticker, a sword's
//! damage, sweep and wear, the reach, and the food it costs. Expected values are worked out
//! from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::world::Stack;
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim, Slot};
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

/// A sim with a stone floor from -16 to 16 at y 0.
fn sim() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -16..=16 {
        for z in -16..=16 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    sim
}

fn cow(sim: &mut Sim, at: [f64; 3]) -> u64 {
    let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
    sim.summon_mob("cow", at, &opts).expect("a cow")
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the entity").health
}

fn sword() -> Stack {
    Stack { item: "minecraft:diamond_sword".to_string(), count: 1, max: 1, components: None }
}

/// A bare hand deals the player's attack damage of 1 at full strength, which an attack speed
/// of 4 reaches in 5 ticks; the swing starts it again, so a second hit at once deals
/// `1 * (0.2 + 0.1 * 0.1 * 0.8)`, its strength being `0.5 / 5`.
#[test]
fn a_fist_hits_by_its_attack_strength() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let a = cow(&mut sim, [2.0, 1.0, 0.5]);
    let b = cow(&mut sim, [0.5, 1.0, 2.0]);
    sim.run(10);
    assert!(sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 9.0);
    assert!(sim.player_attack(p, b));
    assert_eq!(health(&sim, b), 10.0 - (0.2f32 + 0.1 * 0.1 * 0.8));
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 0.2);
}

/// A diamond sword adds 6 and takes the attack speed to 1.6, 12.5 ticks to full strength; a
/// full hit on the ground sweeps the cow beside the target for `1 + 0 * 7`, and the sword wears
/// by one (`weapon`'s `item_damage_per_attack`).
#[test]
fn a_sword_hits_hard_and_sweeps() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(sword()), ..Default::default() });
    let a = cow(&mut sim, [2.5, 1.0, 0.5]);
    let b = cow(&mut sim, [2.5, 1.0, 1.7]);
    let far = cow(&mut sim, [6.5, 1.0, 0.5]);
    sim.run(20);
    assert!(sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 3.0);
    assert_eq!(health(&sim, b), 9.0);
    assert_eq!(health(&sim, far), 10.0);
    assert_eq!(damage_value(sim.living_by_id(p).unwrap().item(Slot::MainHand).unwrap()), 1);
}

/// A hit at half strength is no sweep, and the sword's strength counts from when it came into
/// the hand.
#[test]
fn a_weak_sword_hit_does_not_sweep() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(sword()), ..Default::default() });
    let a = cow(&mut sim, [2.5, 1.0, 0.5]);
    let b = cow(&mut sim, [2.5, 1.0, 1.7]);
    sim.run(6);
    assert!(sim.player_attack(p, a));
    // Six ticks after the first one reset it: `(5 + 0.5) / 12.5`.
    let s = 5.5f32 / 12.5;
    assert_eq!(health(&sim, a), 10.0 - 7.0 * (0.2 + s * s * 0.8));
    assert_eq!(health(&sim, b), 10.0);
}

/// Out of reach (the entity interaction range of 3, plus 3, from the eyes) nothing is hit, but
/// the swing still starts the strength again.
#[test]
fn a_cow_out_of_reach_is_not_hit() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let a = cow(&mut sim, [8.5, 1.0, 0.5]);
    sim.run(10);
    assert!(!sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 10.0);
}

/// A creative player's sword does not wear, and its hit costs no food.
#[test]
fn a_creative_player_spares_its_sword() {
    let mut sim = sim();
    let opts = PlayerOptions { creative: true, main_hand: Some(sword()), ..Default::default() };
    let p = sim.add_player([0.5, 1.0, 0.5], &opts);
    let a = cow(&mut sim, [2.5, 1.0, 0.5]);
    sim.run(20);
    assert!(sim.player_attack(p, a));
    assert_eq!(damage_value(sim.living_by_id(p).unwrap().item(Slot::MainHand).unwrap()), 0);
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 0.0);
}
