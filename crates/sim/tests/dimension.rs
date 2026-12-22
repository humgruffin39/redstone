//! What changes with the dimension: the Nether and the End against the overworld. Expected values
//! are read from `DimensionTypes.bootstrap` and the code each test names.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{Climate, Dimension, MobOptions, Rules, Sim, TemperatureModifier};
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
