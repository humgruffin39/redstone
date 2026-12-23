//! Falls: how `Entity.applyEffectsFromBlocks` adds them up and ends them. Expected values are worked
//! out from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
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

fn put(sim: &mut Sim, at: (i32, i32, i32), block: &str) {
    let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

/// An empty world without random ticks.
fn empty() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    sim
}

/// The same with `block` from -3 to 3 at y 0.
fn floor(block: &str) -> Sim {
    let mut sim = empty();
    for x in -3..=3 {
        for z in -3..=3 {
            put(&mut sim, (x, 0, z), block);
        }
    }
    sim
}

fn entity(sim: &Sim, uid: u64) -> &rdk_sim::Entity {
    sim.entities().iter().find(|e| e.uid == uid).expect("the entity")
}

/// `updateFallDistanceAndCheckFallDamage` adds the exact move, not its nearest float.
#[test]
fn a_fall_adds_up_in_doubles() {
    let mut sim = empty();
    sim.summon_tnt([0.5, 200.0, 0.5], [0.0; 3], 80, 5000);
    let (mut y, mut fell) = (200.0, 0.0);
    for _ in 0..40 {
        sim.run(1);
        let now = entity(&sim, 5000).pos[1];
        fell -= now - y;
        y = now;
        assert_eq!(entity(&sim, 5000).fall_distance, fell);
    }
}

/// `Entity.onInsideBlock`: a vine ends the fall of what goes through it with the middle of its
/// feet, however slowly, and not of what only brushes it.
#[test]
fn a_vine_ends_the_fall_of_what_goes_through_its_middle() {
    let fall = |x: f64| {
        let mut sim = empty();
        put(&mut sim, (0, 18, 0), "vine[north=true]");
        sim.summon_tnt([x, 20.0, 0.5], [0.0; 3], 80, 5000);
        // Where the last step that starts in the vine's block starts.
        let mut from = 20.0;
        while entity(&sim, 5000).pos[1] > 17.0 {
            let y = entity(&sim, 5000).pos[1];
            if (18.0..19.0).contains(&y) {
                from = y;
            }
            sim.run(1);
        }
        let e = entity(&sim, 5000);
        (e.fall_distance, from - e.pos[1], 20.0 - e.pos[1])
    };
    let (fell, after, _) = fall(0.5);
    assert!((fell - after).abs() < 1.0e-9, "{fell} {after}");
    let (fell, _, all) = fall(1.2);
    assert!((fell - all).abs() < 1.0e-9, "{fell} {all}");
}

/// The blocks an entity is in act before it lands: it is held by a cobweb it reaches in the very
/// step that ends on the fence under it.
#[test]
fn a_cobweb_on_the_ground_takes_the_fall_of_the_same_step() {
    for tenth in 0..10 {
        let y = 7.5 + tenth as f64 * 0.1;
        for (block, hurt) in [("air", true), ("cobweb", false)] {
            let mut sim = empty();
            put(&mut sim, (0, 0, 0), "oak_fence");
            put(&mut sim, (0, 1, 0), block);
            let m = sim.summon_living("mannequin", [0.5, y, 0.5], &LivingOptions::default()).unwrap();
            sim.run(400);
            assert_eq!(entity(&sim, m).pos[1], 1.5, "{block} from {y}");
            assert_eq!(sim.living_by_id(m).unwrap().health < 20.0, hurt, "{block} from {y}");
        }
    }
}

/// `Fluid.getFallDistanceMultiplier` of lava: half the fall is left after each tick that starts in
/// it.
#[test]
fn lava_halves_a_fall_each_tick() {
    let mut sim = empty();
    for y in 0..20 {
        put(&mut sim, (0, y, 0), "lava");
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            put(&mut sim, (x, y, z), "glass");
        }
    }
    sim.summon_tnt([0.5, 23.0, 0.5], [0.0; 3], 80, 5000);
    let (mut y, mut fell, mut lava) = (23.0, 0.0, false);
    let mut halved = 0;
    for _ in 0..30 {
        sim.run(1);
        let now = entity(&sim, 5000).pos[1];
        fell -= now - y;
        if lava {
            fell *= 0.5;
            halved += 1;
        }
        assert_eq!(entity(&sim, 5000).fall_distance, fell);
        // `updateFluidInteraction` at the end of its tick.
        lava = now + 0.001 <= 20.0;
        y = now;
    }
    assert!(halved > 5);
}

/// `EntityFluidInteraction.visitedFluidDuringMovement`: a falling block never looks for the fluids
/// it is in, which would forget the water it went through, so its fall never counts again.
#[test]
fn an_anvil_that_fell_through_water_hurts_nothing() {
    for (block, health) in [("air", 0.0), ("water", 20.0)] {
        let mut sim = floor("stone");
        put(&mut sim, (0, 26, 0), block);
        let m = sim.summon_living("mannequin", [0.5, 1.0, 0.5], &LivingOptions::default()).unwrap();
        let anvil = sim.data().id_of(&BlockState::parse("anvil").unwrap()).unwrap();
        sim.place(Pos::new(0, 30, 0), anvil).unwrap();
        sim.run(60);
        assert_eq!(sim.living_by_id(m).map_or(0.0, |l| l.health), health, "{block}");
    }
}

/// `ItemEntity.tick` repeats the moves of the last tick it moved while it lies still, and with them
/// the end of its fall, so the farmland under it draws again.
#[test]
fn an_item_lying_still_lands_again() {
    let draws = |block: &str, uid: u64| {
        let mut sim = floor(block);
        sim.summon_item([0.5, 2.0, 0.5], [0.0; 3], "stone", 1, uid);
        while !entity(&sim, uid).on_ground {
            sim.run(1);
        }
        let mut level = sim.level_random();
        sim.run(20);
        let end = sim.level_random().next_long();
        // How many floats the level's generator gave.
        let floats = (0..100).find(|_| {
            let here = level.clone().next_long() == end;
            level.next_float();
            here
        });
        floats.expect("floats only")
    };
    // One of four ticks moves it again, by its id, which ends the moves down.
    let mut again: Vec<i32> = (5000..5004).map(|uid| draws("farmland[moisture=7]", uid)).collect();
    again.sort();
    assert_eq!(again, [0, 1, 2, 3]);
    assert!((5000..5004).all(|uid| draws("stone", uid) == 0));
}

/// `AbstractMinecart.move`: the blocks a minecart is in act on it, and it lands, before its move is
/// added to its fall. A minecart with TNT explodes from three blocks without the last step.
#[test]
fn a_minecart_lands_before_its_last_step_counts() {
    // `MinecartTNT.causeFallDamage`: 3 blocks and more.
    let explodes = |y: f64| {
        let mut sim = floor("stone");
        let cart = sim.summon_minecart("tnt_minecart", [0.5, y, 0.5], [0.0; 3]).unwrap();
        let mut last = y;
        for _ in 0..40 {
            if entity(&sim, cart).on_ground {
                break;
            }
            last = entity(&sim, cart).pos[1];
            sim.run(1);
            if !sim.entities().iter().any(|e| e.uid == cart) {
                return (true, y - last);
            }
        }
        (false, y - last)
    };
    let (gone, before) = explodes(4.001);
    assert!(!gone && before < 3.0, "{before}");
    let (gone, before) = explodes(4.9);
    assert!(gone && before >= 3.0, "{before}");
}

/// `NewMinecartBehavior.moveAlongTrack` applies the blocks twice, and each time the whole step adds
/// to the fall.
#[test]
fn an_improved_minecart_falls_twice_as_far() {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.minecart_improvements = true;
    let mut sim = Sim::new(data, rules);
    let cart = sim.summon_minecart("minecart", [0.5, 50.0, 0.5], [0.0; 3]).unwrap();
    sim.run(10);
    let e = entity(&sim, cart);
    assert!((e.fall_distance - 2.0 * (50.0 - e.pos[1])).abs() < 1.0e-9, "{} {}", e.fall_distance, e.pos[1]);
}

/// `AbstractBoat.checkFallDamage` no longer looks for water under the boat, and the second time the
/// blocks act on it adds nothing to its fall.
#[test]
fn a_boat_falls_over_water_too() {
    let mut sim = empty();
    put(&mut sim, (0, 47, 0), "water");
    put(&mut sim, (0, 46, 0), "stone");
    let boat = sim.summon_boat("oak_boat", [0.5, 50.0, 0.5], 0.0).unwrap();
    let (mut y, mut fell) = (50.0, 0.0);
    while y > 48.5 {
        sim.run(1);
        let now = entity(&sim, boat).pos[1];
        fell -= now - y;
        y = now;
        assert_eq!(entity(&sim, boat).fall_distance, fell, "at {y}");
    }
}

/// `ServerPlayer.fallDamageResettingHack`: a player's step through a ladder forgets the fall before
/// it, and one through water all of it.
#[test]
fn a_player_s_step_through_a_ladder_or_water_ends_its_fall() {
    for (block, fell) in [("air", 4.5), ("vine[north=true]", 0.5), ("water", 0.0)] {
        let mut sim = empty();
        put(&mut sim, (0, 6, 0), block);
        let p = sim.add_player([0.5, 11.0, 0.5], &PlayerOptions::default());
        assert!(sim.walk_player(p, [0.5, 7.0, 0.5], false));
        assert_eq!(entity(&sim, p).fall_distance, 4.0);
        assert!(sim.walk_player(p, [0.5, 6.5, 0.5], false));
        assert_eq!(entity(&sim, p).fall_distance, fell, "{block}");
    }
}

/// `playEntityOnFireExtinguishedSound`: whatever burns hisses as water puts it out, its pitch drawn
/// from its own generator, but only once in 20 ticks.
#[test]
fn what_is_put_out_hisses_once_in_twenty_ticks() {
    for (wait, hisses) in [(5, 1), (25, 2)] {
        let mut sim = floor("stone");
        put(&mut sim, (0, 1, 0), "water");
        sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "stone", 1, 5000);
        // Its splash comes with its second fluid update.
        sim.run(40);
        let mut own = sim.entity_random(5000).unwrap();
        sim.set_entity_fire(5000, 100);
        sim.run(wait);
        sim.set_entity_fire(5000, 100);
        sim.run(1);
        for _ in 0..hisses * 2 {
            own.next_float();
        }
        assert_eq!(sim.entity_random(5000).unwrap().next_long(), own.next_long(), "{wait}");
    }
}
