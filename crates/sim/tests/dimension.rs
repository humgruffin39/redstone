//! What changes with the dimension: the Nether and the End against the overworld. Expected values
//! are read from `DimensionTypes.bootstrap` and the code each test names.

use rdk_core::data::GameData;
use rdk_sim::{Climate, Dimension, Rules, TemperatureModifier};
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
