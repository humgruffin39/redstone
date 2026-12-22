//! What depends on the biome: mob variants, sheep colours, villager types, spawn rules, and what
//! bone meal grows. The instance's game data was dumped before biomes were, so the tests add what
//! `Registry.java` writes for them, taken from the game's `BiomeTagsProvider`, `OverworldBiomes`
//! and the variants' `bootstrap`s.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::SpawnReason;
use rdk_sim::mob::kinds::RabbitVariant;
use rdk_sim::{MobOptions, Rules, Sim};
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let mut d = GameData::from_json(&text).expect("game data");
        let biome = |temperature: f64, rain: bool, attributes: Value, flowers: Value| {
            json!({ "has_precipitation": rain, "temperature": temperature, "downfall": 0.5, "effects": {},
                "attributes": attributes, "bone_meal_features": flowers })
        };
        for (id, def) in [
            ("plains", biome(0.8, true, json!({}), json!(["minecraft:flower_plain"]))),
            ("desert", biome(2.0, false, json!({ "minecraft:gameplay/snow_golem_melts": true }), json!([]))),
            ("snowy_plains", biome(0.0, true, json!({}), json!(["minecraft:flower_default"]))),
            (
                "swamp",
                biome(
                    0.8,
                    true,
                    json!({ "minecraft:gameplay/increased_fire_burnout": { "modifier": "or", "argument": true } }),
                    json!(["minecraft:flower_swamp"]),
                ),
            ),
            ("savanna", biome(2.0, false, json!({}), json!([]))),
            ("warm_ocean", biome(0.5, true, json!({}), json!([]))),
        ] {
            d.biomes.insert(format!("minecraft:{id}"), def);
        }
        let tags = [
            ("spawns_warm_variant_farm_animals", vec!["desert", "savanna", "warm_ocean"]),
            ("spawns_cold_variant_farm_animals", vec!["snowy_plains"]),
            ("spawns_warm_variant_frogs", vec!["desert", "savanna", "warm_ocean"]),
            ("spawns_cold_variant_frogs", vec!["snowy_plains"]),
            ("spawns_white_rabbits", vec!["snowy_plains"]),
            ("spawns_gold_rabbits", vec!["desert"]),
            ("spawns_snow_foxes", vec!["snowy_plains"]),
            ("is_savanna", vec!["savanna"]),
            ("produces_corals_from_bonemeal", vec!["warm_ocean"]),
        ];
        let tags = tags.map(|(t, ids)| {
            (format!("minecraft:{t}"), ids.into_iter().map(|b| format!("minecraft:{b}")).collect::<Vec<_>>())
        });
        d.registry_tags.insert("minecraft:worldgen/biome".into(), tags.into_iter().collect());
        let any = json!({ "spawn_conditions": [{ "priority": 0 }] });
        let there = |biomes: &str| {
            json!({ "spawn_conditions": [{ "condition": { "type": "minecraft:biome", "biomes": biomes }, "priority": 1 }] })
        };
        let farm = vec![
            ("minecraft:cold".to_string(), there("#minecraft:spawns_cold_variant_farm_animals")),
            ("minecraft:temperate".to_string(), any.clone()),
            ("minecraft:warm".to_string(), there("#minecraft:spawns_warm_variant_farm_animals")),
        ];
        let frogs = vec![
            ("minecraft:cold".to_string(), there("#minecraft:spawns_cold_variant_frogs")),
            ("minecraft:temperate".to_string(), any.clone()),
            ("minecraft:warm".to_string(), there("#minecraft:spawns_warm_variant_frogs")),
        ];
        let wolves = vec![
            ("minecraft:pale".to_string(), any.clone()),
            ("minecraft:spotted".to_string(), there("#minecraft:is_savanna")),
            ("minecraft:woods".to_string(), there("minecraft:forest")),
        ];
        let moon = json!({ "type": "minecraft:moon_brightness", "range": { "min": 0.9 } });
        let cats = vec![
            ("minecraft:all_black".to_string(), json!({ "spawn_conditions": [{ "condition": moon, "priority": 1 }] })),
            ("minecraft:tabby".to_string(), any),
        ];
        d.spawn_variants = [("chicken", farm.clone()), ("pig", farm.clone()), ("cow", farm), ("frog", frogs), ("wolf", wolves), ("cat", cats)]
            .into_iter()
            .map(|(k, v)| (format!("minecraft:{k}_variant"), v))
            .collect();
        Arc::new(d)
    })
    .clone()
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn sim(biome: &str, floor: &str) -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    assert!(rules.set_biome(&data, biome));
    let mut sim = Sim::new(data, rules);
    sim.seed(3);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, (x, 0, z), floor);
        }
    }
    sim
}

fn no_note(sim: &Sim, what: &str) {
    assert!(sim.notes().iter().all(|n| !n.what.contains(what)), "{:?}", sim.notes());
}

#[test]
fn a_biome_gives_its_climate_and_attributes() {
    let data = data();
    let mut rules = Rules::detect(&data);
    assert!(rules.set_biome(&data, "swamp"));
    assert!(rules.increased_fire_burnout && !rules.snow_golem_melts);
    assert!(rules.set_biome(&data, "minecraft:desert"));
    assert!(!rules.increased_fire_burnout && rules.snow_golem_melts);
    assert_eq!((rules.biome.has_precipitation, rules.biome.temperature), (false, 2.0));
    assert!(!rules.set_biome(&data, "minecraft:nowhere"), "the game data does not have it");
}

/// `VariantUtils.selectVariantToSpawn`, `Rabbit.getRandomRabbitVariant`,
/// `Fox.Variant.byBiome`, `SheepColorSpawnRules.getSheepColor` and `VillagerType.byBiome`.
#[test]
fn mobs_take_the_variant_of_the_biome() {
    let spawn = |sim: &mut Sim, id: &str| {
        let opts = MobOptions { reason: Some(SpawnReason::Command), no_ai: true, ..Default::default() };
        sim.summon_mob(id, [0.5, 1.0, 0.5], &opts).unwrap()
    };
    let frog = |biome: &str| {
        let mut s = sim(biome, "stone");
        let f = spawn(&mut s, "minecraft:frog");
        no_note(&s, "variant");
        s.frog_state(f).unwrap().0
    };
    assert_eq!([frog("plains"), frog("desert"), frog("snowy_plains")], ["temperate", "warm", "cold"].map(|v| format!("minecraft:{v}")));
    let wolf = |biome: &str| {
        let mut s = sim(biome, "stone");
        let w = spawn(&mut s, "minecraft:wolf");
        rdk_sim::mob::kinds::wolf_ext(&s, w).unwrap().variant
    };
    assert_eq!([wolf("plains"), wolf("savanna")], ["minecraft:pale", "minecraft:spotted"]);
    let fox = |biome: &str| {
        let mut s = sim(biome, "stone");
        let f = spawn(&mut s, "minecraft:fox");
        no_note(&s, "fox");
        rdk_sim::mob::kinds::fox_ext(&s, f).unwrap().variant
    };
    assert_eq!([fox("plains"), fox("snowy_plains")], ["red", "snow"]);
    let rabbits = |biome: &str| {
        let mut s = sim(biome, "stone");
        (0..60).map(|_| spawn(&mut s, "minecraft:rabbit")).collect::<Vec<_>>().iter().map(|&r| s.rabbit_variant(r).unwrap()).collect::<Vec<_>>()
    };
    assert!(rabbits("desert").iter().all(|v| *v == RabbitVariant::Gold));
    let white = rabbits("snowy_plains");
    assert!(white.iter().all(|v| matches!(v, RabbitVariant::White | RabbitVariant::WhiteSplotched)));
    assert!(white.contains(&RabbitVariant::White) && white.contains(&RabbitVariant::WhiteSplotched));
    let commonest = |biome: &str| {
        let mut s = sim(biome, "stone");
        let mut n = std::collections::HashMap::new();
        for _ in 0..60 {
            let sheep = spawn(&mut s, "minecraft:sheep");
            *n.entry(s.sheep_wool(sheep).unwrap().0).or_insert(0) += 1;
        }
        n.into_iter().max_by_key(|e| e.1).unwrap().0
    };
    assert_eq!([commonest("plains"), commonest("desert"), commonest("snowy_plains")], ["white", "brown", "black"]);
    let mut s = sim("desert", "stone");
    let v = spawn(&mut s, "minecraft:villager");
    let i = s.entities().iter().position(|e| e.uid == v).unwrap();
    assert_eq!(format!("{:?}", s.villager_data(i).kind), "Desert");
}

/// `GrassBlock.placeBonemealEffect`: one time in eight a flower of the biome's features, placed at
/// the spot itself; a biome without any grows nothing there, and draws nothing for it.
#[test]
fn bone_meal_on_grass_grows_the_biomes_flowers() {
    let grown = |biome: &str| {
        let mut s = sim(biome, "grass_block[snowy=false]");
        let held = s.held("minecraft:bone_meal");
        for _ in 0..6 {
            assert!(s.use_item_on(Pos::new(0, 0, 0), &held, Dir::Up, [0.5, 1.0, 0.5], Dir::North));
            put(&mut s, (0, 1, 0), "air");
        }
        no_note(&s, "flower");
        let mut out = std::collections::BTreeMap::new();
        for (p, b) in s.blocks() {
            if p.y == 1 {
                *out.entry(s.data().name(b).split('[').next().unwrap().to_string()).or_insert(0) += 1;
            }
        }
        out.remove("short_grass").expect("grass");
        out.remove("tall_grass");
        out
    };
    assert_eq!(grown("swamp").keys().collect::<Vec<_>>(), ["blue_orchid"]);
    assert!(grown("desert").is_empty());
    // `NoiseThresholdProvider`: the noise near the origin is over -0.8, so the high states or
    // dandelions.
    let plains = grown("plains");
    assert!(plains["dandelion"] >= 2 && plains.len() >= 3, "{plains:?}");
    let high = ["dandelion", "poppy", "azure_bluet", "oxeye_daisy", "cornflower"];
    assert!(plains.keys().all(|k| high.contains(&k.as_str())), "{plains:?}");
}

/// `BoneMealItem.growWaterPlant` in a warm ocean: the first try against the side of a block is a
/// wall coral facing the way clicked, and later ones may be corals.
#[test]
fn bone_meal_in_a_warm_ocean_grows_coral() {
    let grown = |biome: &str| {
        let mut s = sim(biome, "sand");
        for x in -8..=8 {
            for z in -8..=8 {
                for y in 1..=3 {
                    put(&mut s, (x, y, z), "water[level=0]");
                }
            }
        }
        put(&mut s, (0, 2, 0), "stone");
        let held = s.held("minecraft:bone_meal");
        assert!(s.use_item_on(Pos::new(0, 2, 0), &held, Dir::East, [1.0, 2.5, 0.5], Dir::West));
        no_note(&s, "coral");
        let beside = s.data().name(s.get(Pos::new(1, 2, 0))).to_string();
        let corals = s.blocks().filter(|&(_, b)| s.data().name(b).contains("coral")).count();
        (beside, corals)
    };
    let (beside, corals) = grown("warm_ocean");
    assert!(beside.contains("_coral_wall_fan[facing=east") && !beside.starts_with("dead"), "{beside}");
    assert!(corals > 1, "{corals}");
    let (beside, corals) = grown("plains");
    assert!(corals == 0 && !beside.contains("coral"), "{beside}");
}
