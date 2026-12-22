//! Comparing a design with a world.

use rdk_bench::diff::{around, diff};
use rdk_bench::{Setup, World};
use rdk_core::transform::{Rotation, rotate_state};
use rdk_core::{Area, BlockState, Pos, Volume};
use rdk_schematic::compare::{Fault, Options};

#[test]
fn a_build_in_a_world_is_found_turned_and_told_apart() {
    let Ok(data) = rdk_bench::game_data("josanism") else { panic!("no game data") };
    let blocks = [
        (Pos::new(0, 0, 0), "stone"),
        (Pos::new(1, 0, 0), "repeater[facing=west,delay=2]"),
        (Pos::new(2, 0, 0), "redstone_lamp"),
        (Pos::new(2, 0, 1), "glass"),
        (Pos::new(2, 1, 1), "observer[facing=up]"),
        (Pos::new(0, 1, 0), "oak_planks"),
    ];
    let mut design = Volume::new(Area::new(Pos::ZERO, Pos::new(2, 1, 1)));
    let mut world = World::sim(data.clone(), 1, Vec::new());
    world.reset(&Setup::new((-12, -12, -12), (14, 14, 14))).unwrap();
    for (p, s) in blocks {
        let state = data.to_state(data.id_of(&BlockState::parse(s).unwrap()).unwrap());
        design.set(p, state.clone());
        // It stands a quarter turn round and moved, without the planks and with another delay.
        if p.y == 1 && p.x == 0 {
            continue;
        }
        let state = if state.is("repeater") { state.with("delay", "4") } else { state };
        let q = Rotation::Cw90.pos(p) + Pos::new(3, 1, -2);
        world.put(&[(q, &rotate_state(&state, Rotation::Cw90).to_string(), "")]).unwrap();
    }
    let c = diff(&mut world, &design, Some(around(&design)), &Options::in_world()).unwrap();
    let mut found: Vec<(Fault, Pos)> = c.differences().map(|d| (d.fault, d.at)).collect();
    found.sort();
    assert_eq!(found, [(Fault::Missing, Pos::new(0, 1, 0)), (Fault::Set, Pos::new(1, 0, 0))], "{}", c.text(9));
    let missing = c.differences().find(|d| d.fault == Fault::Missing).unwrap();
    assert_eq!(missing.actual_at, Rotation::Cw90.pos(Pos::new(0, 1, 0)) + Pos::new(3, 1, -2));
    // Looked for where it is drawn, next to nothing is right.
    let c = diff(&mut world, &design, None, &Options::in_world()).unwrap();
    assert!(c.count(Fault::Missing) >= 4, "{}", c.text(9));
}
