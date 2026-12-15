//! Blocks a player steps on (`Block.stepOn`), and how crouching (`isSteppingCarefully`) keeps
//! magma, redstone ore and turtle eggs from noticing. Expected values are worked out from the
//! game's Java, not recorded from a running game.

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

/// A sim with a stone floor at y 0 and `block` at the origin of it, and a player standing on it.
fn on(block: &str, crouching: bool) -> (Sim, u64) {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -4..=4 {
        for z in -4..=4 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    let s = data.id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(Pos::new(0, 0, 0), s);
    let top = match block.split('[').next() {
        Some("sculk_shrieker") => 0.5,
        Some("turtle_egg") => 0.4375,
        _ => 1.0,
    };
    let p = sim.add_player([0.5, top, 0.5], &PlayerOptions { crouching, ..Default::default() });
    (sim, p)
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the player").health
}

fn name(sim: &Sim) -> String {
    sim.data().name(sim.get(Pos::new(0, 0, 0))).to_string()
}

/// `MagmaBlock.stepOn` burns a player standing on it, 1 a hit, but not one crouching.
#[test]
fn magma_burns_a_player_unless_crouching() {
    let (mut sim, p) = on("magma_block", false);
    sim.run(5);
    assert_eq!(health(&sim, p), 19.0);
    let (mut sim, p) = on("magma_block", true);
    sim.run(5);
    assert_eq!(health(&sim, p), 20.0);
}

/// `RedStoneOreBlock.stepOn` lights the ore under a walking player only.
#[test]
fn redstone_ore_lights_under_a_player_unless_crouching() {
    let (mut sim, _) = on("redstone_ore[lit=false]", false);
    sim.run(2);
    assert_eq!(name(&sim), "redstone_ore[lit=true]");
    let (mut sim, _) = on("redstone_ore[lit=false]", true);
    sim.run(2);
    assert_eq!(name(&sim), "redstone_ore[lit=false]");
}

/// `TurtleEggBlock.stepOn` draws 1 in 100 to crack an egg, but not for a crouching player: no
/// draw is made.
#[test]
fn a_crouching_player_leaves_turtle_eggs_alone() {
    let (mut sim, _) = on("turtle_egg[eggs=4,hatch=0]", true);
    sim.run(20);
    assert_eq!(name(&sim), "turtle_egg[eggs=4,hatch=0]");
    assert!(!sim.notes().iter().any(|n| n.what.contains("cracks one")));
    let (mut sim, _) = on("turtle_egg[eggs=4,hatch=0]", false);
    sim.run(2);
    assert!(sim.notes().iter().any(|n| n.what.contains("cracks one")));
}

/// `SculkShriekerBlock.stepOn` shrieks for a player standing on it, crouching or not.
#[test]
fn a_shrieker_shrieks_under_a_player() {
    for crouching in [false, true] {
        let (mut sim, _) = on("sculk_shrieker[can_summon=false,shrieking=false,waterlogged=false]", crouching);
        sim.load_block_entity(Pos::new(0, 0, 0), rdk_core::nbt::from_snbt("{}").unwrap());
        sim.run(2);
        assert!(name(&sim).contains("shrieking=true"), "{crouching}: {}", name(&sim));
    }
}
