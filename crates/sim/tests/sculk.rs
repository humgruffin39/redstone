//! Sculk sensors hearing vibrations, and frosted ice melting, using the game data of the
//! josanism profile.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{Rules, Sim};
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
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -12..12 {
            for z in -12..12 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn set(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.set(Pos::new(at.0, at.1, at.2), s);
    }

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }
}

/// A piston four blocks away extends: its `block_activate` (frequency 10) reaches the sensor after
/// four ticks, the sensor powers the dust beside it with `15 - floor(15 / 8 * 4)` = 8, stays
/// active for 30 ticks, cools down for 10 and listens again.
#[test]
fn sensor_hears_a_piston_and_powers_dust() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_sensor");
    t.put((0, 1, 1), "redstone_wire[north=side,south=side]");
    t.put((4, 1, 0), "piston[facing=up]");
    t.set((5, 1, 0), "redstone_block");
    // The block event runs in the tick; the selector takes it a game time later.
    t.sim.run(1);
    assert_eq!(t.prop((4, 1, 0), "extended"), "true");
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "inactive");
    let mut ran = 1;
    while t.prop((0, 1, 0), "sculk_sensor_phase") == "inactive" && ran < 20 {
        t.sim.run(1);
        ran += 1;
    }
    assert_eq!(ran, 5, "one tick to choose, then four of travel, received in the fourth");
    assert_eq!(t.prop((0, 1, 0), "power"), "8");
    assert_eq!(t.prop((0, 1, 1), "power"), "8");
    t.sim.run(30);
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "cooldown");
    assert_eq!(t.prop((0, 1, 1), "power"), "0");
    t.sim.run(10);
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "inactive");
}

/// The comparator reads the last frequency while the sensor is active.
#[test]
fn comparator_reads_the_frequency() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_sensor");
    t.put((0, 1, 1), "comparator[facing=north]");
    t.put((0, 1, 2), "redstone_wire[north=side,south=side]");
    t.place((3, 1, 0), "stone");
    t.sim.run(10);
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "active");
    // `block_place` has frequency 13.
    assert_eq!(t.prop((0, 1, 2), "power"), "13");
}

/// Wool between the piston and the sensor blocks every line, so nothing is heard; without it
/// the sensor activates.
#[test]
fn wool_blocks_a_vibration() {
    for wool in [true, false] {
        let mut t = T::new();
        t.put((0, 1, 0), "sculk_sensor");
        if wool {
            t.put((2, 1, 0), "white_wool");
        }
        t.place((4, 1, 0), "stone");
        t.sim.run(10);
        let want = if wool { "inactive" } else { "active" };
        assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), want, "wool: {wool}");
    }
}

/// Placing wool itself is dampened, and breaking it too.
#[test]
fn wool_dampens_its_own_events() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_sensor");
    t.place((3, 1, 0), "white_wool");
    t.sim.run(10);
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "inactive");
    t.sim.mine(Pos::new(3, 1, 0));
    t.sim.run(10);
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "inactive");
}

/// A calibrated sensor with a signal of 10 behind it hears a piston (frequency 10) but not a
/// placed block (13).
#[test]
fn calibrated_sensor_filters_by_frequency() {
    for (piston, want) in [(false, "inactive"), (true, "active")] {
        let mut t = T::new();
        // Facing north, so the input is on the south side.
        t.put((0, 1, 0), "calibrated_sculk_sensor[facing=north]");
        t.put((0, 1, 1), "target[power=10]");
        if piston {
            t.put((4, 1, 0), "piston[facing=up]");
            t.set((5, 1, 0), "redstone_block");
        } else {
            t.place((4, 1, 0), "stone");
        }
        t.sim.run(10);
        assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), want, "piston: {piston}");
    }
}

/// Of two events in the same game time the nearer wins; the sensor's power follows its
/// distance.
#[test]
fn the_nearest_vibration_of_a_tick_wins() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_sensor");
    t.put((0, 1, 1), "redstone_wire[north=side,south=side]");
    t.place((6, 1, 0), "stone");
    t.place((2, 1, 0), "stone");
    t.sim.run(10);
    // `15 - floor(15 / 8 * 2)` = 12.
    assert_eq!(t.prop((0, 1, 0), "power"), "12");
}

/// Frosted ice in daylight ages and melts to water.
#[test]
fn frosted_ice_melts_in_daylight() {
    let mut t = T::new();
    t.sim.seed(3);
    t.set((0, 1, 0), "frosted_ice");
    assert_eq!(t.sim.scheduled().len(), 1);
    t.sim.run(1000);
    assert_eq!(t.name((0, 1, 0)), "water[level=0]");
}

/// A sensor's own power, placed without the tick that would end it, is reset on placing.
#[test]
fn a_placed_powered_sensor_loses_its_power() {
    let mut t = T::new();
    t.set((0, 1, 0), "sculk_sensor[power=7]");
    assert_eq!(t.prop((0, 1, 0), "power"), "0");
}

/// Sand falls and lands three blocks away: `hit_ground` has frequency 2, which the comparator
/// passes on.
#[test]
fn sensor_hears_sand_land() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_sensor");
    t.put((0, 1, 1), "comparator[facing=north]");
    t.put((0, 1, 2), "redstone_wire[north=side,south=side]");
    t.set((3, 6, 0), "sand");
    let mut ran = 0;
    while t.prop((0, 1, 0), "sculk_sensor_phase") == "inactive" && ran < 40 {
        t.sim.run(1);
        ran += 1;
    }
    assert_eq!(t.name((3, 1, 0)), "sand");
    assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "active");
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 2), "power"), "2");
}

/// `SculkSensorBlock.stepOn`: a cow on a sensor sets it off at once; a warden does not.
#[test]
fn a_warden_does_not_set_off_a_sensor_it_stands_on() {
    for (mob, active) in [("cow", true), ("warden", false)] {
        let mut t = T::new();
        t.place((0, 1, 0), "sculk_sensor");
        let opts = rdk_sim::MobOptions { reason: None, ..Default::default() };
        t.sim.summon_mob(mob, [0.5, 1.5, 0.5], &opts).expect("a mob");
        t.sim.run(3);
        assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase") != "inactive", active, "{mob}");
    }
}

/// `BellBlock.attemptToRing`: a bell rung by redstone or by a click sends `block_change`
/// (frequency 11), and losing the signal sends nothing.
#[test]
fn sensor_hears_a_bell() {
    for clicked in [false, true] {
        let mut t = T::new();
        t.place((0, 1, 0), "sculk_sensor");
        t.put((0, 1, 1), "comparator[facing=north]");
        t.put((0, 1, 2), "redstone_wire[north=side,south=side]");
        t.put((4, 1, 0), "bell[attachment=floor,facing=north]");
        if clicked {
            assert!(t.sim.use_block_on(Pos::new(4, 1, 0), Dir::South, [4.5, 1.5, 0.75], Dir::North));
        } else {
            t.set((5, 1, 0), "redstone_block");
        }
        t.sim.run(10);
        assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "active", "clicked: {clicked}");
        assert_eq!(t.prop((0, 1, 2), "power"), "11", "clicked: {clicked}");
        t.sim.run(60);
        t.set((5, 1, 0), "air");
        t.sim.run(10);
        assert_eq!(t.prop((0, 1, 0), "sculk_sensor_phase"), "inactive", "clicked: {clicked}");
    }
}
