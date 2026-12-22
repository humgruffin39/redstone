//! Blocks from a world of before 1.13 finding out about their neighbours, as `UpgradeData` does.

use rdk_core::data::GameData;
use rdk_core::nbt::{from_snbt, to_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::{Rules, Sim};
use std::sync::Arc;

const A: Pos = Pos::new(0, 1, 0);
const B: Pos = Pos::new(1, 1, 0);

fn sim(a: &str, b: &str) -> Sim {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    let data = Arc::new(GameData::from_json(&text).expect("game data"));
    let mut sim = Sim::new(data.clone(), Rules::detect(&data));
    for (p, s) in [(A.below(), "stone"), (B.below(), "stone"), (A, a), (B, b)] {
        sim.put(p, data.id_of(&BlockState::parse(s).unwrap()).unwrap());
    }
    sim
}

fn prop(sim: &Sim, p: Pos, key: &str) -> String {
    sim.data().get(sim.get(p), key).unwrap().to_string()
}

#[test]
fn a_fence_joins_what_stands_beside_it() {
    let mut sim = sim("oak_fence", "stone");
    sim.settle_flattened(&[A]);
    assert_eq!([prop(&sim, A, "east"), prop(&sim, A, "west")], ["true", "false"]);
}

#[test]
fn two_single_chests_become_one_and_swap_what_they_hold() {
    let mut sim = sim("chest[facing=north]", "chest[facing=north]");
    let tag = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:dirt\",count:1}]}";
    sim.load_block_entity(A, from_snbt(tag).unwrap());
    sim.settle_flattened(&[A, B]);
    // East of a chest that faces north is clockwise of its facing.
    assert_eq!([prop(&sim, A, "type"), prop(&sim, B, "type")], ["left", "right"]);
    let holds = |p| to_snbt(&sim.block_entity_data(p).unwrap()).contains("minecraft:dirt");
    assert_eq!([holds(A), holds(B)], [false, true]);
}

#[test]
fn a_ripe_stem_beside_its_fruit_is_attached_to_it() {
    let mut sim = sim("pumpkin_stem[age=7]", "pumpkin");
    sim.settle_flattened(&[A]);
    assert_eq!(sim.data().to_state(sim.get(A)).full(), "minecraft:attached_pumpkin_stem[facing=east]");
}

#[test]
fn an_observer_does_not_see_the_world_being_upgraded() {
    let mut sim = sim("observer[facing=east]", "stone");
    sim.settle_flattened(&[A]);
    assert!(sim.scheduled().is_empty());
}
