//! The world border: its size and tests, and what the game keeps inside it.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::border::{MAX_SIZE, WorldBorder};
use rdk_sim::world::{Data, Stack};
use rdk_sim::{LivingOptions, PlayerOptions, Rules, Sim};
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

/// `PistonBaseBlock.isPushable` fails for a block outside; air outside takes one from inside.
#[test]
fn a_piston_pushes_nothing_over_the_border() {
    for (x, extends) in [(3, true), (4, false)] {
        let mut t = T::new(10.0);
        t.put((x, 1, 0), "piston[facing=east]");
        t.put((x + 1, 1, 0), "stone");
        let lever = t.s("redstone_block");
        t.sim.set(Pos::new(x - 1, 1, 0), lever);
        t.sim.run(4);
        let extended = t.sim.data().get(t.sim.get(Pos::new(x, 1, 0)), "extended") == Some("true");
        assert_eq!(extended, extends, "a piston at x = {x}");
    }
}

/// `LevelChunk.isTicking`.
#[test]
fn a_block_entity_outside_the_border_does_not_tick() {
    for (x, moves) in [(4, true), (5, false)] {
        let mut t = T::new(10.0);
        t.put((x, 1, 0), "hopper[facing=down]");
        t.put((x, 0, 0), "barrel");
        t.sim.summon_item([x as f64 + 0.5, 2.0, 0.5], [0.0; 3], "minecraft:stone", 1, 900);
        t.sim.run(30);
        let Data::Container(inv) = &t.sim.block_entity(Pos::new(x, 0, 0)).unwrap().data else { panic!("a barrel") };
        assert_eq!(inv.items.iter().flatten().count() == 1, moves, "a hopper at x = {x}");
    }
}

/// `Projectile.hitTargetOrDeflectSelf`: `REVERSE` at a power of 0.2, a tenth of the speed back.
#[test]
fn an_arrow_bounces_off_the_border_and_a_snowball_breaks() {
    let mut t = T::new(10.0);
    let shot = |item: &str| Stack { item: item.into(), count: 1, max: 64, components: None };
    let a = t.sim.summon_projectile(shot("minecraft:arrow"), [4.0, 10.0, 0.5], [2.0, 0.0, 0.0], None).unwrap();
    let s = t.sim.summon_projectile(shot("minecraft:snowball"), [4.0, 20.0, 0.5], [2.0, 0.0, 0.0], None).unwrap();
    t.sim.tick();
    assert_eq!(t.pos(a)[0], 5.0 - 1.0e-5f32 as f64);
    let vel = t.sim.entities().iter().find(|e| e.uid == a).unwrap().vel;
    assert!((vel[0] - 2.0 * -0.1 * 0.99f32 as f64).abs() < 1.0e-9, "{vel:?}");
    assert!(!t.sim.entities().iter().any(|e| e.uid == s && e.alive));
}

/// `LivingEntity.baseTick`: past the safe zone, `max(1, floor(-dist * damagePerBlock))`.
#[test]
fn a_player_outside_the_border_is_hurt_past_the_safe_zone() {
    for (x, damage) in [(9.5, 0.0), (11.5, 1.0), (25.5, 3.0)] {
        let mut t = T::new(10.0);
        t.put((x as i32, 0, 0), "stone");
        let p = t.sim.add_player([x, 1.0, 0.5], &PlayerOptions::default());
        t.sim.run(2);
        let l = t.sim.living_by_id(p).unwrap();
        assert_eq!(l.health, 20.0 - damage, "at x = {x}");
    }
}

/// `ServerLevel.mayInteract`.
#[test]
fn a_player_uses_and_breaks_nothing_outside_the_border() {
    let mut t = T::new(10.0);
    for (x, works) in [(4, true), (5, false)] {
        t.put((x, 0, 0), "stone");
        t.put((x, 1, 0), "lever[face=floor,facing=north,powered=false]");
        assert_eq!(t.sim.use_block(Pos::new(x, 1, 0), Dir::South), works);
        assert_eq!(t.sim.mine(Pos::new(x, 1, 0)), works);
    }
}

/// `DismountHelper.canDismountTo`: the place beside a minecart must be inside the border.
#[test]
fn a_rider_gets_off_inside_the_border() {
    let mut t = T::new(10.0);
    t.floor(0, "stone");
    let c = t.sim.summon_minecart("minecraft:minecart", [4.4, 1.0, 0.5], [0.0; 3]).unwrap();
    let m = t.sim.summon_living("mannequin", [4.4, 1.0, 2.5], &LivingOptions::default()).unwrap();
    assert!(t.sim.start_riding(m, c));
    for x in 3..5 {
        for z in -1..2 {
            // Everything inside the border but one place is taken.
            if (x, z) != (3, 1) {
                t.put((x, 1, z), if (x, z) == (4, 0) { "air" } else { "stone" });
                t.put((x, 2, z), if (x, z) == (4, 0) { "air" } else { "stone" });
            }
        }
    }
    t.sim.stop_riding(m);
    assert_eq!(t.pos(m), [3.5, 1.0, 1.5]);
}

/// `Level.noCollision(x, z, aabb)`: a random teleport counts the border from where it goes, and
/// finds no room at the edge that `clampVec3ToBound` puts it on.
#[test]
fn chorus_fruit_takes_nobody_into_the_border() {
    let mut t = T::new(4.0);
    t.floor(0, "stone");
    let m = t.sim.summon_living("mannequin", [0.5, 1.0, 0.5], &LivingOptions::default()).unwrap();
    let mut moved = 0;
    for _ in 0..100 {
        let i = t.sim.entities().iter().position(|e| e.uid == m).unwrap();
        moved += t.sim.eat_chorus_fruit(i) as i32;
        let at = t.pos(m);
        assert!(at[0].abs() <= 1.7 && at[2].abs() <= 1.7, "{at:?}");
    }
    assert!(moved > 0);
}
