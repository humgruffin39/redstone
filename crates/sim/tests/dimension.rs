//! What changes with the dimension: the Nether and the End against the overworld. Expected values
//! are read from `DimensionTypes.bootstrap` and the code each test names.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{Climate, Dimension, MobOptions, Rules, Sim, SpawnReason, TemperatureModifier};
use rdk_sim::mob::goal::Goal;
use rdk_sim::mob::goals::RestrictSunGoal;
use serde_json::json;
use std::sync::{Arc, OnceLock};

fn load() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(load())).clone()
}

fn rules(dimension: Dimension) -> Rules {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    rules.set_dimension(&data(), dimension);
    rules
}

#[test]
fn the_overworld_is_the_default_and_choosing_it_changes_nothing() {
    let plain = Rules::detect(&data());
    let mut chosen = plain.clone();
    chosen.set_dimension(&data(), Dimension::Overworld);
    assert_eq!(serde_json::to_value(&plain).unwrap(), serde_json::to_value(&chosen).unwrap());
    assert_eq!(plain.dimension, Dimension::Overworld);
}

#[test]
fn a_dimension_is_read_from_its_id() {
    assert_eq!("the_nether".parse(), Ok(Dimension::TheNether));
    assert_eq!("minecraft:the_end".parse(), Ok(Dimension::TheEnd));
    assert!("nowhere".parse::<Dimension>().is_err());
    for d in Dimension::ALL {
        assert_eq!(d.id().parse(), Ok(d));
    }
}

/// The layers of `EnvironmentAttributeSystem.addDefaultLayers`: the biome's over the dimension's,
/// and a setting made by hand over both.
#[test]
fn the_biome_wins_over_the_dimension_and_a_setting_over_both() {
    let mut data = load();
    let wet = json!({ "minecraft:gameplay/snow_golem_melts": { "modifier": "and", "argument": false },
        "minecraft:gameplay/piglins_zombify": { "modifier": "or", "argument": false } });
    data.biomes.insert("minecraft:cool".into(), json!({ "has_precipitation": false, "temperature": 0.5, "attributes": wet }));

    let mut r = Rules::detect(&data);
    r.set_dimension(&data, Dimension::TheNether);
    assert!(r.snow_golem_melts && !r.piglins_zombify);
    assert_eq!(r.biome_id, "minecraft:nether_wastes");
    let dry = |temperature| Climate { has_precipitation: false, temperature, temperature_modifier: TemperatureModifier::None };
    assert_eq!(r.biome, dry(2.0));

    assert!(r.set_biome(&data, "cool"));
    assert!(!r.snow_golem_melts, "the biome turns it off");
    assert!(!r.piglins_zombify, "false or false: the biome's layer goes over the Nether's value");
    r.piglins_zombify = true;
    assert!(r.piglins_zombify && r.dimension == Dimension::TheNether);

    r.set_dimension(&data, Dimension::TheEnd);
    assert!(!r.snow_golem_melts && r.piglins_zombify);
    assert_eq!((r.biome_id.as_str(), r.biome), ("minecraft:the_end", dry(0.5)));
}

#[test]
fn only_the_overworld_can_have_weather() {
    assert_eq!(Dimension::ALL.map(Dimension::can_have_weather), [true, false, false]);
    assert_eq!(Dimension::ALL.map(|d| (d.kind().min_y, d.kind().max_y())), [(-64, 319), (0, 255), (0, 255)]);
    assert_eq!(rules(Dimension::TheNether).dimension, Dimension::TheNether);
}

/// `Entity.updateFluidInteraction`: flowing lava pushes by 0.007 a tick where `FAST_LAVA` is on, and
/// elsewhere by 0.00233, raised to 0.0045 for what hardly moves.
#[test]
fn nether_lava_pushes_harder() {
    let pushed = |dimension| {
        let mut sim = Sim::new(data(), rules(dimension));
        sim.seed(1);
        let s = |text: &str| data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        for x in -3..=3 {
            for z in -3..=3 {
                sim.put(Pos::new(x, 9, z), s("stone"));
            }
        }
        for (x, level) in [(-1, 0), (0, 2), (1, 4)] {
            sim.put(Pos::new(x, 10, 0), s(&format!("lava[level={level}]")));
            for z in [-1, 1] {
                sim.put(Pos::new(x, 10, z), s("stone"));
            }
        }
        let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
        let m = sim.summon_mob("magma_cube", [0.5, 10.0, 0.5], &opts).expect("a magma cube");
        sim.run(1);
        sim.entities().iter().find(|e| e.uid == m).unwrap().vel[0]
    };
    let (overworld, nether) = (pushed(Dimension::Overworld), pushed(Dimension::TheNether));
    assert!(overworld > 0.0 && nether > overworld * 1.2, "{overworld} {nether}");
}

/// `LevelReader.getLightLevelDependentMagicValue` runs from the dimension's ambient light up:
/// `lerp(ambientLight, 0, 1)` in the dark.
#[test]
fn the_dark_is_as_bright_as_the_ambient_light() {
    let dark = |dimension| {
        let mut sim = Sim::new(data(), rules(dimension));
        let stone = data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -1..=1 {
            for y in 0..=2 {
                for z in -1..=1 {
                    if (x, y, z) != (0, 1, 0) {
                        sim.put(Pos::new(x, y, z), stone);
                    }
                }
            }
        }
        sim.light_magic_value(Pos::new(0, 1, 0))
    };
    assert_eq!(dark(Dimension::Overworld), 0.0);
    assert_eq!(dark(Dimension::TheNether), 0.1);
    assert_eq!(dark(Dimension::TheEnd), 0.25);
}

/// `Level.isBrightOutside` is false where the time is fixed, so that `RestrictSunGoal` never
/// starts there.
#[test]
fn it_is_never_bright_outside_where_time_is_fixed() {
    let restricts = |dimension| {
        let mut sim = Sim::new(data(), rules(dimension));
        sim.set_clock(6000);
        let stone = data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        sim.put(Pos::new(0, 0, 0), stone);
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("skeleton", [0.5, 1.0, 0.5], &opts).expect("a skeleton");
        let i = sim.entity_index(uid).unwrap();
        RestrictSunGoal::new().can_use(&mut sim, i)
    };
    assert!(restricts(Dimension::Overworld));
    assert!(!restricts(Dimension::TheEnd));
}

/// A world of `dimension` with a stone floor from -12 to 12 at y 10, its clock at `clock`.
fn floor(dimension: Dimension, clock: i64) -> Sim {
    let mut sim = Sim::new(data(), rules(dimension));
    sim.seed(1);
    sim.start_at(1, clock);
    let stone = data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -12..=12 {
        for z in -12..=12 {
            sim.put(Pos::new(x, 10, z), stone);
        }
    }
    sim
}

/// `LevelLightEngine` has no sky engine without `hasSkyLight`; `Level.updateSkyBrightness` reads
/// `SKY_LIGHT_LEVEL`, 4 in the Nether and 15 in the End, where no timeline or weather changes it.
#[test]
fn sky_light_and_its_darkness_follow_the_dimension() {
    let pos = Pos::new(0, 11, 0);
    for (dimension, sky, by_day, by_night) in
        [(Dimension::Overworld, 15, 0, 11), (Dimension::TheNether, 0, 11, 11), (Dimension::TheEnd, 15, 0, 0)]
    {
        for (clock, darken) in [(6000, by_day), (18000, by_night)] {
            let mut sim = floor(dimension, clock);
            assert_eq!(sim.sky_darken(), darken, "{dimension:?} at {clock}");
            sim.run(1);
            assert_eq!(sim.sky_darken(), darken, "{dimension:?} at {clock}");
            assert_eq!(sim.sky_light(pos), sky);
            assert_eq!(sim.can_see_sky(pos), sky == 15);
            assert_eq!(sim.raw_brightness(pos, 0), sky);
        }
    }
}

/// `MONSTERS_BURN` is true only by the overworld's day (`Timelines.OVERWORLD_DAY`).
#[test]
fn a_zombie_burns_only_under_the_overworld_s_sun() {
    let burnt = |dimension| {
        let mut sim = floor(dimension, 6000);
        let opts = MobOptions { no_ai: true, persistent: true, reason: None, ..Default::default() };
        let z = sim.summon_mob("zombie", [0.5, 11.0, 0.5], &opts).expect("a zombie");
        sim.run(200);
        sim.living_by_id(z).is_none_or(|l| l.health < 20.0)
    };
    assert_eq!(Dimension::ALL.map(burnt), [true, false, false]);
}

/// `Monster.isDarkEnoughToSpawn` in the Nether: a block light limit of 15 refuses nothing, and
/// `ConstantInt.of(7)` allows a brightness up to 7 without a draw.
#[test]
fn nether_monsters_spawn_in_a_light_of_seven() {
    let mut sim = floor(Dimension::TheNether, 6000);
    let glowstone = data().id_of(&BlockState::parse("glowstone").unwrap()).unwrap();
    sim.put(Pos::new(0, 11, 0), glowstone);
    for light in 4..=14 {
        let pos = Pos::new(15 - light, 11, 0);
        assert_eq!(sim.block_light(pos), light);
        for _ in 0..40 {
            let mut r = sim.level_random();
            assert_eq!(sim.spawn_rules_allow("minecraft:wither_skeleton", SpawnReason::Natural, pos), light <= 7, "{light}");
            r.next_int(32);
            assert_eq!(sim.level_random().next_long(), r.next_long(), "one draw at {light}");
        }
    }
}

/// The same in the End: `ConstantInt.of(15)` allows any brightness of the sky, which refuses only
/// by `15 > nextInt(32)`; a block light limit of 0 refuses the least block light.
#[test]
fn endermen_spawn_under_the_end_s_sky() {
    let mut sim = floor(Dimension::TheEnd, 6000);
    let pos = Pos::new(12, 11, 0);
    let mut came = 0;
    for _ in 0..200 {
        let mut r = sim.level_random();
        let dark = r.next_int(32) >= 15;
        assert_eq!(sim.spawn_rules_allow("minecraft:enderman", SpawnReason::Natural, pos), dark);
        assert_eq!(sim.level_random().next_long(), r.next_long());
        came += dark as i32;
    }
    assert!((60..=150).contains(&came), "{came}");
    let glowstone = data().id_of(&BlockState::parse("glowstone").unwrap()).unwrap();
    sim.put(Pos::new(0, 11, 0), glowstone);
    assert_eq!(sim.block_light(pos), 3);
    assert!((0..40).all(|_| !sim.spawn_rules_allow("minecraft:enderman", SpawnReason::Natural, pos)));
}

/// `BaseFireBlock.inPortalDimension`: fire in an obsidian frame opens a portal in the overworld
/// and the Nether, and only burns in the End.
#[test]
fn fire_opens_no_portal_in_the_end() {
    for dimension in Dimension::ALL {
        let mut sim = Sim::new(data(), rules(dimension));
        let s = |text: &str| data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        for x in 0..4 {
            for y in 70..75 {
                if x == 0 || x == 3 || y == 70 || y == 74 {
                    sim.put(Pos::new(x, y, 0), s("obsidian"));
                }
            }
        }
        sim.set(Pos::new(1, 71, 0), s("fire"));
        let name = data().name(sim.get(Pos::new(1, 71, 0))).to_string();
        assert_eq!(name.starts_with("nether_portal"), dimension != Dimension::TheEnd, "{dimension:?}: {name}");
        assert!(dimension != Dimension::TheEnd || name.starts_with("fire"), "{name}");
    }
}

/// `BaseFireBlock.isPortal`: a dispenser with flint and steel that faces up or down draws which
/// way to look for a portal once there is a frame block beside the open air in front of it.
#[test]
fn a_dispenser_lighting_down_draws_a_portal_axis() {
    let after = |dimension, facing: &str, beside: &str| {
        let mut sim = Sim::new(data(), rules(dimension));
        sim.seed(5);
        let s = |text: &str| data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        let at = Pos::new(0, 80, 0);
        let front = if facing == "down" { Pos::new(0, 79, 0) } else { Pos::new(1, 80, 0) };
        sim.put(at, s(&format!("dispenser[facing={facing}]")));
        sim.put(Pos::new(front.x, front.y, 1), s(beside));
        let flint = r#"{Items:[{Slot:0b,id:"minecraft:flint_and_steel",count:1}]}"#;
        sim.load_block_entity(at, rdk_core::nbt::from_snbt(flint).unwrap());
        sim.set(Pos::new(0, 81, 0), s("redstone_block"));
        sim.run(6);
        sim.level_random()
    };
    let (over, end) = (Dimension::Overworld, Dimension::TheEnd);
    let mut plain = after(over, "down", "stone");
    plain.next_int(2);
    assert_eq!(after(over, "down", "obsidian").next_long(), plain.next_long());
    for (dimension, facing) in [(over, "east"), (end, "down")] {
        let (mut frame, mut plain) = (after(dimension, facing, "obsidian"), after(dimension, facing, "stone"));
        assert_eq!(frame.next_long(), plain.next_long(), "{dimension:?} {facing}");
    }
}
