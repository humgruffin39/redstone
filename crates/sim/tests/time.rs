//! The time of day: the overworld clock, the sky darkness, daylight detectors and creaking hearts,
//! against values the game's own classes give (`Timelines.OVERWORLD_DAY` sampled through
//! `Timeline.createTrackSampler`, and `DaylightDetectorBlock.updateSignalStrength`'s arithmetic).

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos, StatePattern};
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
        T::with(Rules::detect(&data()))
    }

    fn with(rules: Rules) -> T {
        let mut sim = Sim::new(data(), rules);
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..4 {
            for z in -3..4 {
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

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    fn power(&self, at: (i32, i32, i32)) -> i32 {
        self.prop(at, "power").parse().unwrap()
    }
}

/// From the game: clock total ticks; `Level.getSkyDarken`; `EYEBLOSSOM_OPEN` as a boolean;
/// `CREAKING_ACTIVE`; a daylight detector's power under sky light 15 and 14; the same inverted;
/// then the bits of `SUN_ANGLE`, `SKY_LIGHT_LEVEL` and `TURTLE_EGG_HATCH_CHANCE`.
type Row = (i64, i32, bool, bool, [i32; 2], [i32; 2], u32, u32, u32);

#[rustfmt::skip]
const DAY: &[Row] = &[
    (0, 0, false, false, [7, 7], [0, 1], 0x438d2fea, 0x41630467, 0x3b03126f),
    (500, 0, false, false, [8, 8], [0, 1], 0x43910762, 0x41700000, 0x3b03126f),
    (1000, 0, false, false, [10, 9], [0, 1], 0x4394c5da, 0x41700000, 0x3b03126f),
    (1500, 0, false, false, [11, 10], [0, 1], 0x43986ae8, 0x41700000, 0x3b03126f),
    (2000, 0, false, false, [12, 11], [0, 1], 0x439bf4df, 0x41700000, 0x3b03126f),
    (2500, 0, false, false, [13, 12], [0, 1], 0x439f6297, 0x41700000, 0x3b03126f),
    (3000, 0, false, false, [13, 12], [0, 1], 0x43a2b364, 0x41700000, 0x3b03126f),
    (3500, 0, false, false, [14, 13], [0, 1], 0x43a5e581, 0x41700000, 0x3b03126f),
    (4000, 0, false, false, [14, 13], [0, 1], 0x43a8f888, 0x41700000, 0x3b03126f),
    (4500, 0, false, false, [15, 14], [0, 1], 0x43abebb4, 0x41700000, 0x3b03126f),
    (5000, 0, false, false, [15, 14], [0, 1], 0x43aebe5f, 0x41700000, 0x3b03126f),
    (5500, 0, false, false, [15, 14], [0, 1], 0x43b16ff9, 0x41700000, 0x3b03126f),
    (6000, 0, false, false, [15, 14], [0, 1], 0x0, 0x41700000, 0x3b03126f),
    (6500, 0, false, false, [15, 14], [0, 1], 0x40a40246, 0x41700000, 0x3b03126f),
    (7000, 0, false, false, [15, 14], [0, 1], 0x4128341f, 0x41700000, 0x3b03126f),
    (7500, 0, false, false, [15, 14], [0, 1], 0x418144c0, 0x41700000, 0x3b03126f),
    (8000, 0, false, false, [14, 13], [0, 1], 0x41b07789, 0x41700000, 0x3b03126f),
    (8500, 0, false, false, [14, 13], [0, 1], 0x41e1a7e7, 0x41700000, 0x3b03126f),
    (9000, 0, false, false, [13, 12], [0, 1], 0x420a64ee, 0x41700000, 0x3b03126f),
    (9500, 0, false, false, [13, 12], [0, 1], 0x4224eb49, 0x41700000, 0x3b03126f),
    (10000, 0, false, false, [12, 11], [0, 1], 0x42405908, 0x41700000, 0x3b03126f),
    (10500, 0, false, false, [11, 10], [0, 1], 0x425ca8bd, 0x41700000, 0x3b03126f),
    (11000, 0, false, false, [10, 9], [0, 1], 0x4279d139, 0x41700000, 0x3b03126f),
    (11500, 0, false, false, [8, 8], [0, 1], 0x428be27a, 0x41700000, 0x3b03126f),
    (12000, 0, false, false, [7, 7], [0, 1], 0x429b4057, 0x41630467, 0x3b03126f),
    (12500, 3, false, false, [4, 4], [3, 4], 0x42aafa8a, 0x413235ac, 0x3b03126f),
    (13000, 6, true, true, [2, 2], [6, 7], 0x42bb0aec, 0x410166f1, 0x3b03126f),
    (13500, 9, true, true, [1, 1], [9, 10], 0x42cb6af6, 0x40a1306a, 0x3b03126f),
    (14000, 11, true, true, [0, 0], [11, 12], 0x42dc13cb, 0x40800000, 0x3b03126f),
    (14500, 11, true, true, [0, 0], [11, 12], 0x42ecfe38, 0x40800000, 0x3b03126f),
    (15000, 11, true, true, [0, 0], [11, 12], 0x42fe22bc, 0x40800000, 0x3b03126f),
    (15500, 11, true, true, [0, 0], [11, 12], 0x4307bcc9, 0x40800000, 0x3b03126f),
    (16000, 11, true, true, [0, 0], [11, 12], 0x43107d5b, 0x40800000, 0x3b03126f),
    (16500, 11, true, true, [0, 0], [11, 12], 0x43194efd, 0x40800000, 0x3b03126f),
    (17000, 11, true, true, [0, 0], [11, 12], 0x43222d7b, 0x40800000, 0x3b03126f),
    (17500, 11, true, true, [0, 0], [11, 12], 0x432b1495, 0x40800000, 0x3b03126f),
    (18000, 11, true, true, [0, 0], [11, 12], 0x43340000, 0x40800000, 0x3b03126f),
    (18500, 11, true, true, [0, 0], [11, 12], 0x433ceb6a, 0x40800000, 0x3b03126f),
    (19000, 11, true, true, [0, 0], [11, 12], 0x4345d285, 0x40800000, 0x3b03126f),
    (19500, 11, true, true, [0, 0], [11, 12], 0x434eb102, 0x40800000, 0x3b03126f),
    (20000, 11, true, true, [0, 0], [11, 12], 0x435782a2, 0x40800000, 0x3b03126f),
    (20500, 11, true, true, [0, 0], [11, 12], 0x43604339, 0x40800000, 0x3b03126f),
    (21000, 11, true, true, [0, 0], [11, 12], 0x4368eea3, 0x40800000, 0x3b03126f),
    (21500, 11, true, true, [0, 0], [11, 12], 0x437180e4, 0x40800000, 0x3f800000),
    (22000, 11, true, true, [0, 0], [11, 12], 0x4379f61b, 0x40800000, 0x3b03126f),
    (22500, 9, true, true, [1, 1], [9, 10], 0x43812542, 0x40a1306b, 0x3b03126f),
    (23000, 6, true, true, [2, 2], [6, 7], 0x43853d45, 0x410166f2, 0x3b03126f),
    (23500, 3, false, false, [4, 4], [3, 4], 0x4389415e, 0x413235ac, 0x3b03126f),
    (1, 0, false, false, [7, 7], [0, 1], 0x438d31e9, 0x41631d64, 0x3b03126f),
    (132, 0, false, false, [7, 7], [0, 1], 0x438e35db, 0x416fe702, 0x3b03126f),
    (133, 0, false, false, [7, 7], [0, 1], 0x438e37d5, 0x41700000, 0x3b03126f),
    (134, 0, false, false, [7, 7], [0, 1], 0x438e39d0, 0x41700000, 0x3b03126f),
    (730, 0, false, false, [9, 8], [0, 1], 0x4392c39f, 0x41700000, 0x3b03126f),
    (11867, 0, false, false, [7, 7], [0, 1], 0x429720ac, 0x41700000, 0x3b03126f),
    (12542, 4, false, false, [4, 4], [4, 5], 0x42ac50c1, 0x412e1c1d, 0x3b03126f),
    (12599, 4, false, false, [4, 3], [4, 5], 0x42ae2228, 0x41288bb6, 0x3b03126f),
    (12600, 4, true, true, [4, 3], [4, 5], 0x42ae2a54, 0x412872b9, 0x3b03126f),
    (12601, 4, true, true, [4, 3], [4, 5], 0x42ae3280, 0x412859bb, 0x3b03126f),
    (13670, 11, true, true, [0, 0], [11, 12], 0x42d10d30, 0x40800000, 0x3b03126f),
    (18000, 11, true, true, [0, 0], [11, 12], 0x43340000, 0x40800000, 0x3b03126f),
    (21061, 11, true, true, [0, 0], [11, 12], 0x4369fbc3, 0x40800000, 0x3b03126f),
    (21062, 11, true, true, [0, 0], [11, 12], 0x436a002c, 0x40800000, 0x3f800000),
    (21904, 11, true, true, [0, 0], [11, 12], 0x437858d1, 0x40800000, 0x3f800000),
    (21905, 11, true, true, [0, 0], [11, 12], 0x43785d21, 0x40800000, 0x3b03126f),
    (22330, 11, true, true, [0, 0], [11, 12], 0x437f7967, 0x40800000, 0x3b03126f),
    (23400, 4, true, true, [4, 3], [4, 5], 0x4388756b, 0x412872bb, 0x3b03126f),
    (23401, 4, false, false, [4, 3], [4, 5], 0x43887777, 0x41288bb7, 0x3b03126f),
    (23999, 0, false, false, [7, 7], [0, 1], 0x438d2ded, 0x4162eb6b, 0x3b03126f),
    (24000, 0, false, false, [7, 7], [0, 1], 0x438d2fea, 0x41630467, 0x3b03126f),
    (30000, 0, false, false, [15, 14], [0, 1], 0x0, 0x41700000, 0x3b03126f),
    (1000000, 11, true, true, [0, 0], [11, 12], 0x43107d5b, 0x40800000, 0x3b03126f),
    (100013000, 0, false, false, [15, 14], [0, 1], 0x43aebe5f, 0x41700000, 0x3b03126f),
];

#[test]
fn a_new_world_starts_at_clock_zero_by_day() {
    let t = T::new();
    assert_eq!((t.sim.clock(), t.sim.game_time(), t.sim.sky_darken()), (0, 0, 0));
}

#[test]
fn the_sky_darkens_as_the_game_works_it_out() {
    let mut t = T::new();
    for &(clock, darken, ..) in DAY {
        t.sim.set_clock(clock);
        assert_eq!(t.sim.sky_darken(), darken, "set to {clock}");
        // A tick moves the clock first, then works out the sky darkness.
        t.sim.set_clock(clock - 1);
        t.sim.run(1);
        assert_eq!(t.sim.clock(), clock);
        assert_eq!(t.sim.sky_darken(), darken, "ticked to {clock}");
    }
}

#[test]
fn the_clock_stops_with_the_game_rule_advance_time() {
    let mut rules = Rules::detect(&data());
    assert!(rules.advance_time, "josanism runs with advance_time on");
    let mut t = T::with(rules.clone());
    t.sim.set_clock(12000);
    t.sim.run(1000);
    assert_eq!((t.sim.clock(), t.sim.game_time(), t.sim.sky_darken()), (13000, 1000, 6));

    rules.advance_time = false;
    let mut t = T::with(rules);
    t.sim.set_clock(12000);
    t.put((0, 1, 0), "daylight_detector[inverted=true,power=0]");
    t.sim.run(1000);
    assert_eq!((t.sim.clock(), t.sim.game_time(), t.sim.sky_darken()), (12000, 1000, 0));
    // The game time still runs, so the detector still updates.
    assert_eq!(t.power((0, 1, 0)), 0);
}

#[test]
fn a_daylight_detector_follows_the_day_in_the_open_under_glass_and_under_leaves() {
    for (cover, sky) in [(None, 15), (Some("glass"), 15), (Some("oak_leaves[persistent=true]"), 14)] {
        for inverted in [false, true] {
            let mut t = T::new();
            t.put((0, 1, 0), &format!("daylight_detector[inverted={inverted},power=0]"));
            if let Some(c) = cover {
                t.put((0, 3, 0), c);
            }
            assert_eq!(t.sim.sky_light(Pos::new(0, 1, 0)), sky, "under {cover:?}");
            for &(clock, _, _, _, normal, inv, ..) in DAY {
                let clock = if clock < 20 { clock + 24000 } else { clock };
                // The detector updates on the 20th tick, with the clock moved to `clock`.
                t.sim.set_clock(clock - 20);
                t.sim.run(20);
                assert_eq!(t.sim.clock(), clock);
                let want = if inverted { inv } else { normal }[if sky == 15 { 0 } else { 1 }];
                assert_eq!(t.power((0, 1, 0)), want, "at {clock} under {cover:?}, inverted {inverted}");
            }
        }
    }
}

#[test]
fn a_daylight_detector_updates_only_when_the_game_time_is_a_multiple_of_twenty() {
    let mut t = T::new();
    t.sim.set_clock(6000);
    t.put((0, 1, 0), "daylight_detector[inverted=false,power=0]");
    t.put((1, 1, 0), "redstone_lamp[lit=false]");
    t.sim.run(19);
    assert_eq!(t.power((0, 1, 0)), 0);
    t.sim.run(1);
    assert_eq!((t.sim.game_time(), t.power((0, 1, 0))), (20, 15));
    assert_eq!(t.prop((1, 1, 0), "lit"), "true", "the power reaches its neighbours");
    // Night falls between two updates; the power follows only at the next one.
    t.sim.set_clock(18000);
    t.sim.run(19);
    assert_eq!(t.power((0, 1, 0)), 15);
    t.sim.run(1);
    assert_eq!((t.sim.game_time(), t.power((0, 1, 0))), (40, 0));
}

#[test]
fn using_a_daylight_detector_inverts_it_and_updates_its_power_at_once() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    t.put((0, 1, 0), "daylight_detector[inverted=false,power=0]");
    assert!(t.sim.use_block(Pos::new(0, 1, 0), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "inverted"), "true");
    // 15 less the sky light of 15 darkened by 11.
    assert_eq!(t.power((0, 1, 0)), 11);
    assert!(t.sim.notes().is_empty(), "{:?}", t.sim.notes());
}

/// The state an uprooted heart between two upright logs takes in its tick after the log above
/// it is set upright with the clock at `clock` (the tick moves it to `clock + 1`).
fn heart_wakes(clock: i64) -> String {
    let mut t = T::new();
    t.put((0, 1, 0), "pale_oak_log[axis=y]");
    t.put((0, 2, 0), "creaking_heart[axis=y,creaking_heart_state=uprooted,natural=false]");
    t.put((0, 3, 0), "pale_oak_log[axis=x]");
    t.sim.set_clock(clock);
    t.sim.set(Pos::new(0, 3, 0), t.s("pale_oak_log[axis=y]"));
    t.sim.run(1);
    t.prop((0, 2, 0), "creaking_heart_state")
}

#[test]
fn a_creaking_heart_wakes_awake_by_night_and_dormant_by_day() {
    assert_eq!(heart_wakes(12598), "dormant");
    assert_eq!(heart_wakes(12599), "awake");
    assert_eq!(heart_wakes(23399), "awake");
    assert_eq!(heart_wakes(23400), "dormant");
    for &(clock, _, _, creaking, ..) in DAY {
        assert_eq!(heart_wakes(clock - 1), if creaking { "awake" } else { "dormant" }, "at {clock}");
    }
}

#[test]
fn a_creaking_heart_placed_between_logs_takes_the_time_of_day() {
    for (clock, want) in [(6000, "dormant"), (13000, "awake")] {
        let mut t = T::new();
        t.put((0, 1, 0), "pale_oak_log[axis=y]");
        t.put((0, 3, 0), "pale_oak_log[axis=y]");
        t.sim.set_clock(clock);
        let pattern = StatePattern::parse("minecraft:creaking_heart[axis=y]").unwrap();
        let (click, _) = t.sim.best_click(Pos::new(0, 2, 0), &pattern).expect("a click places it");
        let heart = t.sim.data().block_index("minecraft:creaking_heart").unwrap();
        t.sim.place_click(heart, &click).expect("placed");
        assert_eq!(t.prop((0, 2, 0), "creaking_heart_state"), want, "at {clock}");
    }
}
