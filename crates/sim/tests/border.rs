//! The world border: its size and tests, and what the game keeps inside it.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::border::{MAX_SIZE, WorldBorder};
use rdk_sim::{LivingOptions, Rules, Sim};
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

struct T {
    sim: Sim,
}

impl T {
    /// A level whose border is `size` wide about the origin.
    fn new(size: f64) -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        sim.world_border_mut().set_size(size);
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn floor(&mut self, y: i32, text: &str) {
        for x in -12..13 {
            for z in -12..13 {
                self.put((x, y, z), text);
            }
        }
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }
}

#[test]
fn the_default_border_ends_at_the_largest_world_size() {
    let b = WorldBorder::default();
    // `5.999997E7F` as a float is 59 999 968, and `absoluteMaxSize` cuts the edges at 29 999 984.
    assert_eq!(b.size(), 59_999_968.0);
    assert_eq!(b.size(), MAX_SIZE);
    assert_eq!(b.edges(), [-29_999_984.0, -29_999_984.0, 29_999_984.0, 29_999_984.0]);
    assert!(b.contains_block(Pos::new(29_999_983, 0, -29_999_984)));
    assert!(!b.contains_block(Pos::new(29_999_984, 0, 0)));
}

#[test]
fn the_near_edges_are_inside_and_the_far_ones_outside() {
    let mut b = WorldBorder::default();
    b.set_size(10.0);
    b.set_center(100.0, -20.0);
    assert_eq!(b.edges(), [95.0, -25.0, 105.0, -15.0]);
    assert!(b.contains_block(Pos::new(95, 0, -25)) && b.contains_block(Pos::new(104, 0, -16)));
    assert!(!b.contains_block(Pos::new(105, 0, -20)) && !b.contains_block(Pos::new(100, 0, -15)));
    // A box may end on the far edge: `maxX - 1.0E-5F`.
    assert!(b.contains_box(&[104.0, 0.0, -16.0, 105.0, 1.0, -15.0]));
    assert!(!b.contains_box(&[104.1, 0.0, -16.0, 105.1, 1.0, -15.0]));
    assert!(!b.contains_box(&[94.9, 0.0, -20.0, 95.5, 1.0, -19.0]));
    // Chunk 6 is x 96 to 111 and chunk -2 is z -32 to -17.
    assert!(!b.contains_chunk(6, -2));
    b.set_size(64.0);
    assert!(b.contains_chunk(6, -2));
    assert_eq!(b.distance(100.0, -20.0), 32.0);
    assert_eq!(b.distance(130.0, -20.0), 2.0);
    assert_eq!(b.distance(135.0, -20.0), -3.0);
    assert_eq!(b.clamp([0.0, 7.0, 0.0]), [68.0, 7.0, 0.0]);
    assert_eq!(b.clamp([500.0, 7.0, 0.0])[0], 132.0 - 1.0e-5f32 as f64);
    assert_eq!(b.clamp_to_block([500.0, 7.5, 0.0]), Pos::new(131, 7, 0));
}

/// `MovingBorderExtent`: the edges are at the size of the tick before, and after its ticks it
/// stands still at its target.
#[test]
fn a_growing_border_lags_a_tick_behind_its_size() {
    let mut t = T::new(10.0);
    t.sim.world_border_mut().lerp_size_between(10.0, 20.0, 10);
    assert_eq!(t.sim.world_border().lerp_speed(), 1.0);
    t.sim.tick();
    assert_eq!(t.sim.world_border().size(), 11.0);
    assert_eq!(t.sim.world_border().edges()[2], 5.0);
    t.sim.tick();
    assert_eq!(t.sim.world_border().edges()[2], 5.5);
    assert_eq!(t.sim.world_border().lerp_time(), 8);
    t.sim.run(7);
    assert_eq!(t.sim.world_border().edges()[2], 9.0);
    t.sim.tick();
    assert_eq!(t.sim.world_border().edges()[2], 10.0);
    assert_eq!((t.sim.world_border().size(), t.sim.world_border().lerp_time()), (20.0, 0));
}

#[test]
fn an_entity_inside_stops_at_the_border_and_one_outside_does_not() {
    let mut t = T::new(10.0);
    t.floor(0, "stone");
    let c = t.sim.summon_minecart("minecraft:minecart", [4.2, 1.0, 0.5], [2.0, 0.0, 0.0]).unwrap();
    t.sim.run(20);
    // Its box, 0.98 wide, ends on the edge at 5.
    assert!((t.pos(c)[0] - (5.0 - 0.49)).abs() < 1.0e-6, "{:?}", t.pos(c));
    // One wholly outside, farther than its margin, walks about freely.
    let out = t.sim.summon_minecart("minecraft:minecart", [8.5, 1.0, 0.5], [-0.4, 0.0, 0.0]).unwrap();
    t.sim.tick();
    assert!(t.pos(out)[0] < 8.5);
}

/// The border's shape is of whole blocks (`Math.ceil`), so an entity may pass an edge within a
/// block up to the block's end.
#[test]
fn a_border_within_a_block_is_solid_from_the_next_one() {
    let mut t = T::new(9.0);
    t.floor(0, "stone");
    let c = t.sim.summon_minecart("minecraft:minecart", [4.2, 1.0, 0.5], [2.0, 0.0, 0.0]).unwrap();
    t.sim.run(20);
    assert!((t.pos(c)[0] - (5.0 - 0.49)).abs() < 1.0e-6, "{:?}", t.pos(c));
}

/// `Entity.collide` keeps the border among what a step up must clear.
#[test]
fn a_walking_entity_does_not_step_over_the_border() {
    let mut t = T::new(10.0);
    t.floor(0, "stone");
    let m = t.sim.summon_living("mannequin", [4.0, 1.0, 0.5], &LivingOptions::default()).unwrap();
    t.sim.run(2);
    for e in t.sim.entities_mut_for_tests() {
        e.vel[0] = 1.5;
    }
    t.sim.run(5);
    assert!((t.pos(m)[0] - (5.0 - 0.3)).abs() < 1.0e-6, "{:?}", t.pos(m));
}
