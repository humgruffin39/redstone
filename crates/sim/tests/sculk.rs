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

/// A catalyst at `at` that holds one charge at `from`.
fn charged(t: &mut T, at: (i32, i32, i32), from: (i32, i32, i32), charge: i32) {
    t.put(at, "sculk_catalyst[bloom=false]");
    let (x, y, z) = from;
    let tag = format!("{{cursors:[{{pos:[I;{x},{y},{z}],charge:{charge},decay_delay:1,update_delay:0}}]}}");
    t.sim.load_block_entity(Pos::new(at.0, at.1, at.2), rdk_core::nbt::from_snbt(&tag).unwrap());
}

/// The charge and position of each cursor the catalyst at `at` holds.
fn cursors(t: &T, at: (i32, i32, i32)) -> Vec<(i64, Vec<i32>)> {
    use rdk_core::nbt::Nbt;
    let tag = t.sim.block_entity(Pos::new(at.0, at.1, at.2)).and_then(|b| b.nbt.clone()).unwrap();
    let Some(Nbt::List(l)) = rdk_core::nbt::path(&tag, &["cursors"]).cloned() else { panic!("no cursors in {tag:?}") };
    l.iter()
        .map(|c| {
            let Some(Nbt::IntArray(p)) = rdk_core::nbt::path(c, &["pos"]) else { panic!("{c:?}") };
            (rdk_core::nbt::path(c, &["charge"]).unwrap().as_i64().unwrap(), p.iter().copied().collect())
        })
        .collect()
}

/// `ChargeCursor.update` in the air over stone: a vein grows under the charge
/// (`getSameSpaceSpreader`), and as a vein it turns the stone to sculk for one, whose sides'
/// neighbours grow veins on their tops (`WRAP_AROUND`). The charge moves on to one of those, and
/// the vein it leaves, with only sculk under it, goes (`onDischarged`). It then waits a tick.
#[test]
fn a_charge_turns_the_block_under_it_to_sculk_and_moves_on() {
    let mut t = T::new();
    charged(&mut t, (8, 1, 0), (0, 1, 0), 5);
    t.sim.run(1);
    assert_eq!(t.name((0, 0, 0)), "sculk");
    assert_eq!(t.name((0, 1, 0)), "air");
    let around = [(1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1)];
    for at in around {
        assert!(t.name(at).contains("sculk_vein") && t.prop(at, "down") == "true", "{at:?}: {}", t.name(at));
    }
    let now = cursors(&t, (8, 1, 0));
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].0, 4);
    assert!(around.iter().any(|p| now[0].1 == [p.0, p.1, p.2]), "{now:?}");
    t.sim.run(1);
    assert_eq!(cursors(&t, (8, 1, 0)), now, "the update delay is a tick");
    t.sim.run(1);
    assert_eq!(cursors(&t, (8, 1, 0))[0].0, 3);
}

/// A charge in a water source leaves the water as it was.
#[test]
fn a_charge_leaves_the_water_it_passes() {
    let mut t = T::new();
    for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        t.put((x, 1, z), "stone");
    }
    t.put((0, 1, 0), "water[level=0]");
    charged(&mut t, (8, 1, 0), (0, 1, 0), 3);
    t.sim.run(1);
    let sculk = [(0, 0, 0), (1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1)];
    assert_eq!(sculk.iter().filter(|&&p| t.name(p) == "sculk").count(), 1);
    // `getSameSpaceSpreader` gave the vein every face there is a block for.
    t.sim.run(40);
    assert!(t.name((0, 1, 0)).contains("waterlogged=true") || t.name((0, 1, 0)).starts_with("water"));
}

/// Obsidian is not `sculk_replaceable`: the charge leaves veins on it and no sculk.
#[test]
fn a_charge_cannot_turn_obsidian_to_sculk() {
    let mut t = T::new();
    for x in -12..12 {
        for z in -12..12 {
            t.put((x, 0, z), "obsidian");
        }
    }
    charged(&mut t, (8, 1, 0), (0, 1, 0), 5);
    t.sim.run(1);
    assert!(t.name((0, 1, 0)).contains("sculk_vein"), "{}", t.name((0, 1, 0)));
    t.sim.run(400);
    assert!(t.sim.blocks().all(|(_, s)| t.sim.data().name(s) != "sculk"));
    assert!(cursors(&t, (8, 1, 0)).is_empty(), "the charge halves away");
}

/// `SculkBlock.attemptUseCharge`: growth only 4 blocks or more from the catalyst, on sculk,
/// and shriekers that cannot summon.
#[test]
fn sensors_and_shriekers_grow_away_from_the_catalyst() {
    let (mut sensors, mut shriekers) = (0, 0);
    for seed in 0..12 {
        let mut t = T::new();
        t.sim.seed(seed);
        charged(&mut t, (0, 0, 0), (1, 1, 0), 1000);
        t.sim.run(3000);
        assert!(cursors(&t, (0, 0, 0)).iter().map(|c| c.0).sum::<i64>() < 1000, "seed {seed}");
        let grown: Vec<(Pos, String)> = t
            .sim
            .blocks()
            .map(|(p, s)| (p, t.sim.data().name(s).to_string()))
            .filter(|(_, n)| n.contains("sculk_sensor") || n.contains("sculk_shrieker"))
            .collect();
        for (p, n) in &grown {
            assert!((p.x * p.x + p.z * p.z + (p.y - 1) * (p.y - 1)) >= 16, "seed {seed}: {n} at {p:?}");
            assert_eq!(t.name((p.x, p.y - 1, p.z)), "sculk");
            if n.contains("shrieker") {
                assert!(n.contains("can_summon=false"), "{n}");
                shriekers += 1;
            } else {
                sensors += 1;
            }
        }
    }
    assert!(sensors > shriekers && shriekers > 0, "{sensors} sensors, {shriekers} shriekers");
}

/// Two charges that meet become one while they come to no more than 1000 (`mergeWith`).
#[test]
fn charges_that_meet_merge() {
    for (charge, left) in [(400, 1), (600, 2)] {
        let mut t = T::new();
        t.put((8, 1, 0), "sculk_catalyst[bloom=false]");
        // Cursors that wait stay where they are and still merge.
        let one = format!("{{pos:[I;0,1,0],charge:{charge},update_delay:5}}");
        let tag = rdk_core::nbt::from_snbt(&format!("{{cursors:[{one},{one}]}}")).unwrap();
        t.sim.load_block_entity(Pos::new(8, 1, 0), tag);
        t.sim.run(1);
        assert_eq!(cursors(&t, (8, 1, 0)).len(), left);
        assert_eq!(cursors(&t, (8, 1, 0)).iter().map(|c| c.0).sum::<i64>(), 2 * charge);
    }
}

/// The frequency of what the sensor at `at` last heard, 0 while it hears nothing.
fn heard(t: &T, at: (i32, i32, i32)) -> String {
    t.prop((at.0, at.1, at.2 + 2), "power")
}

/// A sensor whose comparator powers a wire with the frequency it hears.
fn listener(t: &mut T, at: (i32, i32, i32)) {
    t.put(at, "sculk_sensor");
    t.put((at.0, at.1, at.2 + 1), "comparator[facing=north]");
    t.put((at.0, at.1, at.2 + 2), "redstone_wire[north=side,south=side]");
}

/// `AbstractMinecart` emits `MovementEmission.EVENTS` and `isOnRails` counts as walking, so a
/// moving minecart steps, with frequency 1; one that stands still makes nothing.
#[test]
fn sensor_hears_a_minecart_roll_by() {
    for (speed, frequency) in [(0.4, "1"), (0.0, "0")] {
        let mut t = T::new();
        listener(&mut t, (3, 1, 3));
        for x in 0..12 {
            t.put((x, 0, 0), "stone");
            t.put((x, 1, 0), "rail[shape=east_west]");
        }
        t.sim.summon_minecart("minecraft:minecart", [1.5, 1.0625, 0.5], [speed, 0.0, 0.0]).unwrap();
        t.sim.run(20);
        assert_eq!(heard(&t, (3, 1, 3)), frequency, "at speed {speed}");
    }
}

/// Afloat, a boat makes no step but `swim`, with frequency 1 too.
#[test]
fn sensor_hears_a_boat_drift_by() {
    for (speed, frequency) in [(0.6, "1"), (0.0, "0")] {
        let mut t = T::new();
        listener(&mut t, (4, 1, 4));
        for x in -1..14 {
            for z in -3..3 {
                t.put((x, 0, z), "stone");
                t.put((x, 1, z), if x == -1 || x == 13 || z == -3 || z == 2 { "stone" } else { "water" });
            }
        }
        let b = t.sim.summon_boat("oak_boat", [2.5, 1.5, 0.0], 0.0).unwrap();
        for e in t.sim.entities_mut_for_tests() {
            if e.uid == b {
                e.vel[0] = speed;
            }
        }
        t.sim.run(25);
        assert_eq!(heard(&t, (4, 1, 4)), frequency, "at speed {speed}");
    }
}

/// `BrushableBlock.onBrokenAfterFall`: suspicious sand breaks as it lands and gives off
/// `block_destroy`, with frequency 12, over the `hit_ground` of any falling block.
#[test]
fn sensor_hears_suspicious_sand_break() {
    let mut t = T::new();
    listener(&mut t, (0, 1, 0));
    t.set((3, 6, 0), "suspicious_sand[dusted=0]");
    let mut ran = 0;
    while t.prop((0, 1, 0), "sculk_sensor_phase") == "inactive" && ran < 40 {
        t.sim.run(1);
        ran += 1;
    }
    assert_eq!(t.name((3, 1, 0)), "air");
    t.sim.run(2);
    assert_eq!(heard(&t, (0, 1, 0)), "12");
}

/// Blocks that change by themselves are heard: a big dripleaf's leaf (`setTilt`), farmland and a
/// path under a block (`turnToBaseBlock`), snow and a berry bush at a random tick, a sniffer egg and
/// potent sulfur (`onPlace`), and a shelf with power (`neighborChanged`).
#[test]
fn a_sensor_hears_blocks_that_change_by_themselves() {
    let cases = [
        ("big_dripleaf[facing=north,tilt=full]", Some("redstone_block"), 0),
        ("farmland[moisture=0]", Some("stone"), 0),
        ("dirt_path", Some("stone"), 0),
        ("snow[layers=1]", Some("glowstone"), 1000),
        ("sweet_berry_bush[age=1]", Some("glowstone"), 1000),
        ("sniffer_egg", None, 0),
        ("potent_sulfur[potent_sulfur_state=continuous]", None, 0),
        ("oak_shelf[powered=false]", Some("redstone_block"), 0),
        // Not everything that is set down is.
        ("stone", Some("redstone_block"), 1000),
    ];
    for (block, above, ticks) in cases {
        let mut rules = Rules::detect(&data());
        rules.random_tick_speed = ticks;
        let mut t = T { sim: Sim::new(data(), rules) };
        for x in -1..=4 {
            t.put((x, 0, 0), "stone");
        }
        t.put((0, 1, 0), "sculk_sensor");
        t.sim.run(1);
        t.set((3, 1, 0), block);
        if let Some(above) = above {
            // Beside the bush, which wants light, and on the rest.
            let at = if block.contains("bush") || block.starts_with("snow") { (3, 1, 1) } else { (3, 2, 0) };
            t.set(at, above);
        }
        let heard = (0..40).any(|_| {
            t.sim.run(1);
            t.prop((0, 1, 0), "sculk_sensor_phase") == "active"
        });
        assert_eq!(heard, block != "stone", "{block}");
    }
}

/// `CrackingIceBlock.slightlyMelt` and `IceBlock.melt`: each crack is a `block_change`, and melting
/// a `block_destroy`, also in the Nether, where no water is left.
#[test]
fn sensor_hears_ice_crack_and_melt() {
    for (ice, dimension, cracks, left) in [
        ("frosted_ice[age=0]", rdk_sim::Dimension::Overworld, true, "water[level=0]"),
        ("ice", rdk_sim::Dimension::Overworld, false, "water[level=0]"),
        ("ice", rdk_sim::Dimension::TheNether, false, "air"),
    ] {
        let mut rules = Rules::detect(&data());
        rules.set_dimension(&data(), dimension);
        let mut t = T { sim: Sim::new(data(), rules) };
        t.sim.seed(3);
        t.put((0, 0, 0), "stone");
        t.put((0, 1, 1), "sea_lantern");
        t.put((0, 4, 0), "sculk_sensor");
        t.set((0, 1, 0), ice);
        let before = t.name((0, 1, 0));
        for _ in 0..400_000 {
            t.sim.run(1);
            if t.name((0, 1, 0)) != before {
                break;
            }
        }
        assert_eq!(t.name((0, 1, 0)).contains("age=1"), cracks);
        t.sim.run(5);
        assert_eq!(t.prop((0, 4, 0), "sculk_sensor_phase"), "active", "{ice} in {dimension:?}");
        if cracks {
            t.sim.run(2000);
        }
        assert_eq!(t.name((0, 1, 0)), left, "{ice} in {dimension:?}");
    }
}

/// `ServerPlayerGameMode.destroyBlock` runs `Block.playerWillDestroy`, and so its `block_destroy`,
/// for whatever is there, also air: five blocks away it gives `15 - floor(15 / 8 * 5)` = 6.
#[test]
fn sensor_hears_a_player_break_air() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_sensor");
    t.sim.run(1);
    assert!(t.sim.mine(Pos::new(4, 1, 3)));
    t.sim.run(5);
    assert_eq!((t.prop((0, 1, 0), "sculk_sensor_phase"), t.prop((0, 1, 0), "power")), ("active".into(), "6".into()));
}
