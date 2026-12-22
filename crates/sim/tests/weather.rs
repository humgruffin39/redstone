//! Weather: the cycle (`ServerLevel.advanceWeatherCycle`), `/weather`, the rain and thunder levels,
//! where it rains (`Level.isRainingAt`), the biome's temperature, `tickPrecipitation` (snow, ice,
//! cauldrons), lightning (`tickThunder`, `findLightningTargetAround`, the skeleton horse trap) and
//! what the rain does to fire, farmland, entities and mobs. Expected values and draws are worked
//! out from the game's Java (named in each test); the noise values come from the game's own
//! classes.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::{
    Dimension, Climate, EntityKind, Forecast, LegacyRandom, MobOptions, Precipitation, Rules, Sim, TemperatureModifier,
};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

/// The instance's data with the game rule `spawn_mobs` on, for the skeleton horse trap.
fn spawning_data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut d = GameData::from_json(json()).expect("game data");
        d.settings.game_rules.insert("spawn_mobs".into(), "true".into());
        Arc::new(d)
    })
    .clone()
}

/// Snowy plains' climate (`OverworldBiomes.plains(true, ...)`: temperature 0.0).
const SNOWY: Climate =
    Climate { has_precipitation: true, temperature: 0.0, temperature_modifier: TemperatureModifier::None };

struct T {
    sim: Sim,
}

impl T {
    /// The instance's rules (`advance_weather` is off there), no random ticks, and a stone floor
    /// over the chunk at the origin at y 0.
    fn new() -> T {
        let mut rules = Rules::detect(&data());
        rules.random_tick_speed = 0;
        T::with(data(), rules)
    }

    fn with(data: Arc<GameData>, rules: Rules) -> T {
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in 0..16 {
            for z in 0..16 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        format!("minecraft:{}", self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))))
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    /// Steady rain (and thunder): `WeatherData` loaded with long times left, so the levels are 1.
    fn rain(&mut self, thunder: bool) {
        self.sim.load_weather(0, 100000, 100000, true, thunder);
    }

    fn bolts(&self) -> Vec<([f64; 3], bool)> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match e.kind {
                EntityKind::LightningBolt { visual_only, .. } if e.alive => Some((e.pos, visual_only)),
                _ => None,
            })
            .collect()
    }
}

/// `UniformInt.sample`: `nextInt(max - min + 1) + min`.
fn uniform(r: &mut LegacyRandom, min: i32, max: i32) -> i32 {
    r.next_int(max - min + 1) + min
}

/// Whether two generators are at the same point: their next draws agree.
fn same(a: &LegacyRandom, b: &LegacyRandom) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    (0..4).all(|_| a.next_long() == b.next_long())
}

/// `advanceWeatherCycle` on a new world's zeroed `WeatherData`: with nothing left on either
/// time, it draws `THUNDER_DELAY` (12000 to 180000) and then `RAIN_DELAY` (12000 to 180000)
/// from the level's generator; then the times run down a tick at a time with no draws.
#[test]
fn a_new_world_draws_its_first_thunder_and_rain_delays() {
    let mut rules = Rules::detect(&data());
    rules.advance_weather = true;
    rules.random_tick_speed = 0;
    let mut t = T::with(data(), rules);
    t.sim.seed_level_random(42);
    let mut r = LegacyRandom::new(42);
    t.sim.tick();
    let thunder = uniform(&mut r, 12000, 180000);
    let rain = uniform(&mut r, 12000, 180000);
    let w = t.sim.weather().clone();
    assert_eq!((w.thunder_time, w.rain_time, w.raining, w.thundering), (thunder, rain, false, false));
    assert!(same(&t.sim.level_random(), &r));
    t.sim.run(10);
    let w = t.sim.weather();
    assert_eq!((w.thunder_time, w.rain_time), (thunder - 10, rain - 10));
    assert!(same(&t.sim.level_random(), &r), "running down draws nothing");
    assert_eq!(w.rain_level, 0.0);
}

/// `advanceWeatherCycle`: a time that reaches 0 flips the weather; on the next tick, with no time
/// left, the new state's duration is drawn (`RAIN_DURATION`, 12000 to 24000, while raining).
/// The rain level rises by 0.01F a tick from the tick it starts.
#[test]
fn rain_starts_when_its_time_runs_out_then_draws_how_long_it_lasts() {
    let mut rules = Rules::detect(&data());
    rules.advance_weather = true;
    rules.random_tick_speed = 0;
    let mut t = T::with(data(), rules);
    t.sim.load_weather(0, 3, 5, false, false);
    t.sim.seed_level_random(7);
    let mut r = LegacyRandom::new(7);
    t.sim.run(2);
    assert!(!t.sim.weather().raining);
    t.sim.tick();
    let w = t.sim.weather().clone();
    assert!(w.raining && w.rain_time == 0);
    assert_eq!((w.o_rain_level, w.rain_level), (0.0, 0.01));
    // Tick 4: thunder still has a tick left; rain has none, so its duration is drawn.
    t.sim.tick();
    assert_eq!(t.sim.weather().rain_time, uniform(&mut r, 12000, 24000));
    assert_eq!(t.sim.weather().thunder_time, 1);
    // Tick 5 flips thunder on.
    t.sim.tick();
    assert!(t.sim.weather().thundering);
    assert!(same(&t.sim.level_random(), &r));
}

/// The levels move by 0.01F a tick toward `WeatherData` even with `advance_weather` off; it
/// rains (`isRaining`) while the level is over 0.2, and thunders (`isThundering`) while the
/// thunder level times the rain level is over 0.9.
#[test]
fn the_levels_follow_the_weather_a_hundredth_a_tick() {
    let mut t = T::new();
    t.rain(true);
    assert!(t.sim.is_raining() && t.sim.is_thundering());
    t.sim.set_weather(Forecast::Clear, Some(1000));
    // The game's float arithmetic, tick by tick.
    let (mut rain, mut thunder) = (1.0f32, 1.0f32);
    for _ in 0..120 {
        t.sim.tick();
        rain = (rain - 0.01).clamp(0.0, 1.0);
        thunder = (thunder - 0.01).clamp(0.0, 1.0);
        assert_eq!(t.sim.rain_level(1.0), rain);
        assert_eq!(t.sim.thunder_level(1.0), thunder * rain);
        assert_eq!(t.sim.is_raining(), rain as f64 > 0.2);
        assert_eq!(t.sim.is_thundering(), (thunder * rain) as f64 > 0.9);
    }
    assert!(!t.sim.is_raining());
    // `advance_weather` is off: the clear time is not run down.
    assert_eq!(t.sim.weather().clear_weather_time, 1000);
}

/// `WeatherCommand`: with no duration one is drawn (`RAIN_DELAY`, `RAIN_DURATION`,
/// `THUNDER_DURATION`), and `setWeatherParameters` sets the thunder time to the rain time.
#[test]
fn the_weather_command_draws_a_duration_when_given_none() {
    let mut t = T::new();
    t.sim.seed_level_random(3);
    let mut r = LegacyRandom::new(3);
    assert_eq!(t.sim.set_weather(Forecast::Rain, None), -1);
    let d = uniform(&mut r, 12000, 24000);
    let w = t.sim.weather().clone();
    assert_eq!((w.clear_weather_time, w.rain_time, w.thunder_time, w.raining, w.thundering), (0, d, d, true, false));
    t.sim.set_weather(Forecast::Thunder, None);
    let d = uniform(&mut r, 3600, 15600);
    let w = t.sim.weather().clone();
    assert_eq!((w.rain_time, w.thunder_time, w.raining, w.thundering), (d, d, true, true));
    t.sim.set_weather(Forecast::Clear, None);
    let d = uniform(&mut r, 12000, 180000);
    let w = t.sim.weather().clone();
    assert_eq!((w.clear_weather_time, w.rain_time, w.raining, w.thundering), (d, 0, false, false));
    assert_eq!(t.sim.set_weather(Forecast::Thunder, Some(6000)), 6000);
    assert!(same(&t.sim.level_random(), &r), "a given duration draws nothing");
    t.sim.reset_weather_cycle();
    let w = t.sim.weather().clone();
    assert_eq!((w.rain_time, w.thunder_time, w.raining, w.thundering), (0, 0, false, false));
}

/// `advanceWeatherCycle` under `/weather clear`: while clear time is left it runs down and holds
/// the rain and thunder times at 1 (0 for what was on), so on the tick after it ends both run out
/// and flip on.
#[test]
fn clear_weather_holds_the_rain_and_thunder_times_at_one() {
    let mut rules = Rules::detect(&data());
    rules.advance_weather = true;
    rules.random_tick_speed = 0;
    let mut t = T::with(data(), rules);
    t.sim.set_weather(Forecast::Clear, Some(3));
    t.sim.run(3);
    let w = t.sim.weather().clone();
    assert_eq!((w.clear_weather_time, w.rain_time, w.thunder_time), (0, 1, 1));
    // The fourth tick runs the times down to 0, which flips both on.
    t.sim.tick();
    let w = t.sim.weather().clone();
    assert_eq!((w.rain_time, w.thunder_time, w.raining, w.thundering), (0, 0, true, true));
}

/// `Level.isRainingAt`: raining, the sky in sight (`canSeeSky`: sky light 15), nothing that
/// blocks motion above (`MOTION_BLOCKING`), and the biome's precipitation there is rain.
#[test]
fn it_rains_under_the_open_sky_in_a_biome_where_it_rains() {
    let mut t = T::new();
    let open = Pos::new(4, 1, 4);
    assert!(!t.sim.is_raining_at(open), "clear weather");
    t.rain(false);
    assert!(t.sim.is_raining_at(open));
    assert_eq!(t.sim.precipitation_at(open), Precipitation::Rain);
    // Under a stone roof: no sky, and the column's top is above.
    t.put((4, 6, 4), "stone");
    assert!(!t.sim.is_raining_at(open));
    assert!(t.sim.is_raining_at(Pos::new(4, 7, 4)));
    // Glass lets the sky light through but blocks motion: the heightmap stops the rain.
    t.put((8, 6, 8), "glass");
    assert!(t.sim.can_see_sky(Pos::new(8, 1, 8)));
    assert!(!t.sim.is_raining_at(Pos::new(8, 1, 8)));
    // A biome with no precipitation: none anywhere; a snowy one: snow, which is not rain.
    let mut rules = Rules::detect(&data());
    rules.biome.has_precipitation = false;
    let mut dry = T::with(data(), rules);
    dry.rain(false);
    assert_eq!(dry.sim.precipitation_at(open), Precipitation::None);
    let mut rules = Rules::detect(&data());
    rules.biome = SNOWY;
    let mut snowy = T::with(data(), rules);
    snowy.rain(false);
    assert_eq!(snowy.sim.precipitation_at(open), Precipitation::Snow);
    assert!(!snowy.sim.is_raining_at(open));
}

/// From the game's classes (`Biome.TEMPERATURE_NOISE`, `FROZEN_TEMPERATURE_NOISE`,
/// `BIOME_INFO_NOISE`) at (x, z): the bits of `TEMPERATURE_NOISE.get(x / 8.0F, z / 8.0F)`,
/// `FROZEN_TEMPERATURE_NOISE.get(x * 0.05, z * 0.05)`, `BIOME_INFO_NOISE.get(x * 0.2, z * 0.2)`
/// and `BIOME_INFO_NOISE.get(x * 0.09, z * 0.09)`.
#[rustfmt::skip]
const NOISE: &[(i32, i32, u32, u32, u32, u32)] = &[
    (0, 7, 0xbe7e9b7f, 0x3d9a77ba, 0xbe815c0e, 0xbec15c11),
    (17, -3, 0x3d4c75bf, 0x3f155a13, 0x3eb6a737, 0x3e2c401f),
    (-33, 40, 0x3f580c3b, 0xbea2b2fb, 0xbe2c216d, 0xbf01873c),
    (1000, -77, 0xbe8309f5, 0xbe1d4230, 0xbdcd6af7, 0x3dd9fc24),
    (-12345, 6789, 0xbedbc560, 0xbe349962, 0xbf20e7c5, 0x3e7a26bd),
];

/// `Biome.getHeightAdjustedTemperature`: above sea level + 17 (80) it falls by
/// `(noise * 8 + y - 80) * 0.05F / 40.0F`; the `FROZEN` modifier gives 0.2 in ice patches.
#[test]
fn the_temperature_falls_with_height_and_freezes_in_patches() {
    for &(x, z, t, f, i, i9) in NOISE {
        let c = Climate { has_precipitation: true, temperature: 0.2, temperature_modifier: TemperatureModifier::None };
        assert_eq!(c.temperature_at(Pos::new(x, 80, z), 63), 0.2);
        let v = f32::from_bits(t) * 8.0;
        let want = 0.2f32 - (v + 200.0 - 80.0) * 0.05 / 40.0;
        assert_eq!(c.temperature_at(Pos::new(x, 200, z), 63).to_bits(), want.to_bits(), "at {x}, {z}");
        assert_eq!(c.warm_enough_to_rain(Pos::new(x, 200, z), 63), want >= 0.15);
        // `TemperatureModifier.FROZEN.modifyTemperature`.
        let frozen = Climate { temperature_modifier: TemperatureModifier::Frozen, temperature: 0.5, ..c };
        let patches = (f32::from_bits(f) * 7.0) as f64 + f32::from_bits(i) as f64;
        let want = if patches < 0.3 && (f32::from_bits(i9) as f64) < 0.8 { 0.2 } else { 0.5 };
        assert_eq!(frozen.temperature_at(Pos::new(x, 64, z), 63), want, "frozen at {x}, {z}");
    }
}

/// `tickPrecipitation` in a snowy biome: snow falls on the top of the column while it rains, and
/// builds up to `max_snow_accumulation_height` layers (1 on the instance, so no more).
#[test]
fn snow_falls_and_builds_up_to_the_game_rules_height() {
    let mut rules = Rules::detect(&data());
    rules.biome = SNOWY;
    rules.random_tick_speed = 0;
    let mut t = T::with(data(), rules.clone());
    t.sim.tick_precipitation(Pos::new(3, 0, 3));
    assert_eq!(t.name((3, 1, 3)), "minecraft:air", "no snow in clear weather");
    t.rain(false);
    t.sim.tick_precipitation(Pos::new(3, 0, 3));
    assert_eq!(t.prop((3, 1, 3), "layers"), "1");
    t.sim.tick_precipitation(Pos::new(3, 0, 3));
    assert_eq!(t.prop((3, 1, 3), "layers"), "1");
    rules.max_snow_accumulation_height = 3;
    let mut t = T::with(data(), rules);
    t.rain(false);
    for want in ["1", "2", "3", "3"] {
        t.sim.tick_precipitation(Pos::new(3, 0, 3));
        assert_eq!(t.prop((3, 1, 3), "layers"), want);
    }
}

/// `Biome.shouldFreeze`: still water at the top of a column in the cold turns to ice, in any
/// weather, unless water surrounds it on all four sides; not in a warm biome.
#[test]
fn still_water_freezes_in_the_cold_unless_surrounded() {
    let mut rules = Rules::detect(&data());
    rules.biome = SNOWY;
    rules.random_tick_speed = 0;
    let mut t = T::with(data(), rules);
    for x in 4..7 {
        for z in 4..7 {
            t.put((x, 0, z), "water[level=0]");
        }
    }
    t.sim.tick_precipitation(Pos::new(5, 0, 5));
    assert_eq!(t.name((5, 0, 5)), "minecraft:water[level=0]", "surrounded by water");
    t.sim.tick_precipitation(Pos::new(4, 0, 4));
    assert_eq!(t.name((4, 0, 4)), "minecraft:ice");
    let mut warm = T::new();
    warm.put((4, 0, 4), "water[level=0]");
    warm.sim.tick_precipitation(Pos::new(4, 0, 4));
    assert_eq!(warm.name((4, 0, 4)), "minecraft:water[level=0]");
}

/// `CauldronBlock.handlePrecipitation`: each rainy `tickPrecipitation` over a cauldron draws
/// `nextFloat() < 0.05F` (snow: `< 0.1F`) from the level's generator; an empty cauldron fills
/// with a level of water, and `LayeredCauldronBlock` adds levels of its own kind up to 3, drawing
/// each time.
#[test]
fn cauldrons_catch_the_rain_by_the_levels_generator() {
    let mut t = T::new();
    t.put((2, 1, 2), "cauldron");
    t.rain(false);
    t.sim.seed_level_random(11);
    let mut r = LegacyRandom::new(11);
    let mut levels = 0;
    for _ in 0..2000 {
        // RANDOM: `level.getRandom().nextFloat() < 0.05F`.
        let catch = r.next_float() < 0.05;
        t.sim.tick_precipitation(Pos::new(2, 0, 2));
        if catch {
            levels += 1;
        }
        let want = match levels {
            0 => "minecraft:cauldron".to_string(),
            n => format!("minecraft:water_cauldron[level={}]", n.min(3)),
        };
        assert_eq!(t.name((2, 1, 2)), want);
        if levels > 3 {
            break;
        }
    }
    assert!(levels > 3, "the cauldron filled");
    assert!(same(&t.sim.level_random(), &r));
    // Snow fills an empty cauldron with powder snow, by `nextFloat() < 0.1F`.
    let mut rules = Rules::detect(&data());
    rules.biome = SNOWY;
    let mut t = T::with(data(), rules);
    t.put((2, 1, 2), "cauldron");
    t.rain(false);
    t.sim.seed_level_random(5);
    let mut r = LegacyRandom::new(5);
    loop {
        let catch = r.next_float() < 0.1;
        t.sim.tick_precipitation(Pos::new(2, 0, 2));
        if catch {
            assert_eq!(t.name((2, 1, 2)), "minecraft:powder_snow_cauldron[level=1]");
            break;
        }
        assert_eq!(t.name((2, 1, 2)), "minecraft:cauldron");
    }
}

/// `FarmlandBlock.randomTick`: rain on it (`isRainingAt(pos.above())`) keeps it wet like water.
#[test]
fn rain_keeps_farmland_wet() {
    let run = |rain: bool| {
        let mut rules = Rules::detect(&data());
        rules.random_tick_speed = 4096;
        let mut t = T::with(data(), rules);
        t.put((5, 0, 5), "farmland[moisture=7]");
        if rain {
            t.rain(false);
        }
        t.sim.run(5);
        t.prop((5, 0, 5), "moisture")
    };
    assert_eq!(run(true), "7");
    assert_ne!(run(false), "7");
}

/// `FireBlock.tick` in the rain: after the next tick's delay (`nextInt(10)`), fire not on an
/// infiniburn block, where it rains at it or beside it, goes out by
/// `nextFloat() < 0.2F + age * 0.03F`; else it ages by `nextInt(3) / 2`.
#[test]
fn rain_puts_fire_out_by_a_draw() {
    for seed in 0..8 {
        let mut t = T::new();
        t.rain(false);
        t.sim.seed_level_random(seed);
        let fire = t.s("fire");
        t.sim.set(Pos::new(6, 1, 6), fire);
        for _ in 0..200 {
            let due = t.sim.scheduled().iter().any(|k| k.pos == Pos::new(6, 1, 6) && t.sim.delay(k) == 1);
            let mut r = t.sim.level_random();
            let age: i32 = t.prop((6, 1, 6), "age").parse().unwrap();
            t.sim.tick();
            if !due {
                continue;
            }
            r.next_int(10);
            if r.next_float() < 0.2 + age as f32 * 0.03 {
                assert_eq!(t.name((6, 1, 6)), "minecraft:air", "seed {seed}");
                break;
            }
            // Not put out: with nothing to burn around, stone holds it only up to age 3.
            if age > 3 {
                assert_eq!(t.name((6, 1, 6)), "minecraft:air", "seed {seed}");
                break;
            }
            assert!(t.name((6, 1, 6)).starts_with("minecraft:fire"), "seed {seed}");
        }
    }
    // On netherrack (infiniburn) the rain does not reach it.
    let mut t = T::new();
    t.rain(false);
    t.put((6, 0, 6), "netherrack");
    let fire = t.s("fire");
    t.sim.set(Pos::new(6, 1, 6), fire);
    t.sim.run(400);
    assert!(t.name((6, 1, 6)).starts_with("minecraft:fire"));
}

/// `Entity.applyEffectsFromBlocks`: an entity in the rain (`isInRain`) is put out
/// (`clearFire`); under a roof it keeps burning.
#[test]
fn rain_puts_out_burning_entities() {
    let mut t = T::new();
    t.rain(false);
    let opts = MobOptions { reason: None, no_ai: true, ..MobOptions::default() };
    let wet = t.sim.summon_mob("cow", [3.5, 1.0, 3.5], &opts).unwrap();
    t.put((10, 4, 10), "stone");
    let dry = t.sim.summon_mob("cow", [10.5, 1.0, 10.5], &opts).unwrap();
    t.sim.set_entity_fire(wet, 100);
    t.sim.set_entity_fire(dry, 100);
    t.sim.tick();
    assert!(t.sim.entity_fire(wet) <= 0);
    assert!(t.sim.entity_fire(dry) > 0);
}

/// `LivingEntity.aiStep`: a mob sensitive to water (a blaze) is hurt by 1 (`drown`) each tick it
/// is in the rain.
#[test]
fn rain_hurts_a_blaze() {
    let mut t = T::new();
    let opts = MobOptions { reason: None, no_ai: true, ..MobOptions::default() };
    let blaze = t.sim.summon_mob("blaze", [3.5, 1.0, 3.5], &opts).unwrap();
    t.sim.run(2);
    let before = t.sim.living_by_id(blaze).unwrap().health;
    assert_eq!(before, 20.0, "no harm in clear weather");
    t.rain(false);
    t.sim.tick();
    assert!(t.sim.living_by_id(blaze).unwrap().health < before);
}

/// `Level.updateSkyBrightness` with the weather layer: at noon rain blends the sky light level
/// toward 4 by 0.3125 (11.5625: darkness 3) and thunder by 0.52734375 (9.199...: darkness 5).
#[test]
fn rain_and_thunder_darken_the_sky() {
    let mut t = T::new();
    t.sim.set_clock(6000);
    assert_eq!(t.sim.sky_darken(), 0);
    t.rain(false);
    assert_eq!(t.sim.sky_darken(), 3);
    t.rain(true);
    assert_eq!(t.sim.sky_darken(), 5);
    t.sim.tick();
    assert_eq!(t.sim.sky_darken(), 5);
}

/// `Monster.isDarkEnoughToSpawn` in a thunderstorm reads `getMaxLocalRawBrightness(pos, 10)`:
/// at noon under the open sky, 5 rather than 15 less the sky darkness.
#[test]
fn thunder_makes_it_dark_enough_for_monsters() {
    let mut t = T::new();
    t.sim.set_clock(6000);
    t.rain(true);
    let pos = Pos::new(3, 1, 3);
    for seed in 0..64 {
        t.sim.seed_level_random(seed);
        let mut r = LegacyRandom::new(seed);
        // RANDOM: `getBrightness(SKY, pos) > random.nextInt(32)`, then `UniformInt.of(0, 7)`.
        let want = if 15 > r.next_int(32) { false } else { 5 <= uniform(&mut r, 0, 7) };
        assert_eq!(t.sim.monster_dark_enough_to_spawn(pos), want, "seed {seed}");
    }
}

/// `findLightningTargetAround`: the nearest lightning rod topping its column (`WORLD_SURFACE`)
/// within 128 takes the strike above it; a rod under a block does not count.
#[test]
fn lightning_goes_to_a_rod_that_tops_its_column() {
    let mut t = T::new();
    t.put((12, 1, 12), "lightning_rod");
    t.put((1, 1, 1), "lightning_rod");
    t.put((1, 2, 1), "stone");
    assert_eq!(t.sim.find_lightning_target_around(Pos::new(0, 0, 0)), Pos::new(12, 2, 12));
    let mut t = T::new();
    t.put((1, 1, 1), "lightning_rod");
    t.put((1, 2, 1), "stone");
    // No rod counts: the top of the column, where nothing living stands.
    assert_eq!(t.sim.find_lightning_target_around(Pos::new(5, 0, 5)), Pos::new(5, 1, 5));
}

/// `findLightningTargetAround` with living entities under the sky in the column, by three
/// blocks: one is drawn by `nextInt(size)` from the level's generator, in `getEntities` order.
#[test]
fn lightning_picks_a_living_entity_under_the_sky() {
    let mut t = T::new();
    let opts = MobOptions { reason: None, no_ai: true, ..MobOptions::default() };
    let a = t.sim.summon_mob("cow", [5.5, 1.0, 5.5], &opts).unwrap();
    let b = t.sim.summon_mob("cow", [7.5, 1.0, 6.5], &opts).unwrap();
    // Out of reach: four blocks off the column.
    t.sim.summon_mob("cow", [10.5, 1.0, 5.5], &opts).unwrap();
    for seed in 0..6 {
        t.sim.seed_level_random(seed);
        let mut r = LegacyRandom::new(seed);
        let pick = [a, b][r.next_int(2) as usize];
        let at = t.sim.entities().iter().find(|e| e.uid == pick).unwrap().block_pos();
        assert_eq!(t.sim.find_lightning_target_around(Pos::new(5, 0, 5)), at);
    }
}

/// `tickThunder` after its roll: lightning where it rains at the target; none where it does not.
/// With `spawn_mobs` on and `nextDouble() < effectiveDifficulty * 0.01`, the strike is a trap:
/// a skeleton horse at the block's corner and a bolt only for show.
#[test]
fn a_thunderstorm_strike_may_bring_a_skeleton_horse_trap() {
    let mut t = T::new();
    t.rain(true);
    t.sim.thunder_strike(Pos::new(4, 0, 4)).unwrap();
    assert_eq!(t.bolts(), vec![([4.5, 1.0, 4.5], false)]);
    let mut t = T::new();
    t.put((4, 5, 4), "stone");
    t.put((4, 1, 4), "stone");
    // Under a roof the target is the top of the column, the roof, where it rains.
    t.rain(true);
    t.sim.thunder_strike(Pos::new(4, 0, 4)).unwrap();
    assert_eq!(t.bolts(), vec![([4.5, 6.0, 4.5], false)]);
    // Clear weather: no strike.
    let mut t = T::new();
    assert!(t.sim.thunder_strike(Pos::new(4, 0, 4)).is_none());

    let mut rules = Rules::detect(&spawning_data());
    rules.random_tick_speed = 0;
    let mut t = T::with(spawning_data(), rules);
    t.rain(true);
    let target = Pos::new(4, 1, 4);
    let difficulty = t.sim.effective_difficulty(target);
    // A seed whose first double makes the trap.
    let seed = (0..100000i64).find(|&s| LegacyRandom::new(s).next_double() < difficulty as f64 * 0.01).unwrap();
    t.sim.seed_level_random(seed);
    t.sim.thunder_strike(Pos::new(4, 0, 4)).unwrap();
    assert_eq!(t.bolts(), vec![([4.5, 1.0, 4.5], true)]);
    let horse = t
        .sim
        .entities()
        .iter()
        .find(|e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:skeleton_horse"));
    assert_eq!(horse.expect("a skeleton horse").pos, [4.0, 1.0, 4.0]);
    // Over a lightning rod there is no trap: the draw comes first, then the rod check.
    let mut t = T::with(spawning_data(), Rules::detect(&spawning_data()));
    t.rain(true);
    t.put((4, 1, 4), "lightning_rod");
    t.sim.seed_level_random(seed);
    t.sim.thunder_strike(Pos::new(4, 0, 4)).unwrap();
    assert_eq!(t.bolts(), vec![([4.5, 2.0, 4.5], false)]);
}

/// `ServerChunkCache.tickChunks` → `tickThunder`: in a thunderstorm the chunk's first draw of the
/// tick is `nextInt(100000)`, and lightning comes when it is 0; here it goes to the rod.
#[test]
fn a_thunderstorm_strikes_one_tick_in_a_hundred_thousand() {
    let seed = (0..10_000_000i64).find(|&s| LegacyRandom::new(s).next_int(100000) == 0).unwrap();
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let mut t = T::with(data(), rules.clone());
    t.put((9, 1, 9), "lightning_rod");
    t.rain(true);
    t.sim.seed_level_random(seed);
    t.sim.tick();
    assert_eq!(t.bolts().len(), 1);
    assert_eq!(t.bolts()[0].0, [9.5, 2.0, 9.5]);
    // The next seed draws no lightning.
    let mut t = T::with(data(), rules);
    t.put((9, 1, 9), "lightning_rod");
    t.rain(true);
    t.sim.seed_level_random(seed + 1);
    if LegacyRandom::new(seed + 1).next_int(100000) != 0 {
        t.sim.tick();
        assert!(t.bolts().is_empty());
    }
    // In rain without thunder there is no draw.
    let mut t = T::new();
    t.rain(false);
    t.sim.seed_level_random(seed);
    t.sim.tick();
    assert!(same(&t.sim.level_random(), &LegacyRandom::new(seed)));
}

// Mobs.

/// A mob with no `finalizeSpawn`, kept at `at` by nothing but the floor.
fn mob(t: &mut T, id: &str, at: [f64; 3]) -> u64 {
    t.sim.summon_mob(id, at, &MobOptions { reason: None, ..Default::default() }).unwrap()
}

/// `Dolphin.tick`: rain keeps a dolphin on land as wet as water does (`isInWaterOrRain`), and it
/// does not flop about; under a clear sky it dries by one a tick.
#[test]
fn rain_keeps_a_dolphin_wet() {
    let mut t = T::new();
    let d = mob(&mut t, "dolphin", [8.5, 1.0, 8.5]);
    t.sim.run(5);
    assert_eq!(t.sim.dolphin_ext(d).unwrap().moistness, 2395);
    t.rain(false);
    t.sim.run(1);
    assert_eq!(t.sim.dolphin_ext(d).unwrap().moistness, 2400);
    t.sim.run(20);
    assert_eq!(t.sim.dolphin_ext(d).unwrap().moistness, 2400);
}

/// `Wolf.tick`: rain wets a wolf; it shakes itself dry only once out of it.
#[test]
fn rain_wets_a_wolf() {
    let mut t = T::new();
    let w = mob(&mut t, "wolf", [8.5, 1.0, 8.5]);
    t.sim.run(3);
    assert!(!rdk_sim::mob::kinds::wolf_ext(&t.sim, w).unwrap().is_wet);
    t.rain(false);
    t.sim.run(60);
    let e = rdk_sim::mob::kinds::wolf_ext(&t.sim, w).unwrap();
    assert!(e.is_wet && e.shake_anim <= 0.05, "{e:?}");
    t.sim.reset_weather_cycle();
    t.sim.set_rain_level(0.0);
    // `shakeAnimO` reaches 2 after 41 ticks of 0.05F, once it stands still.
    t.sim.run(400);
    assert!(!rdk_sim::mob::kinds::wolf_ext(&t.sim, w).unwrap().is_wet);
}

/// `Panda.tick`: a worried panda sits a thunderstorm out, unless in water, and gets up after it;
/// other pandas do not mind. `isScared` keeps it from eating what it holds.
#[test]
fn thunder_makes_a_worried_panda_sit() {
    use rdk_sim::mob::kinds::Gene;
    let mut t = T::new();
    let worried = mob(&mut t, "panda", [4.5, 1.0, 4.5]);
    let normal = mob(&mut t, "panda", [12.5, 1.0, 12.5]);
    assert!(t.sim.set_panda_genes(worried, Gene::Worried, Gene::Worried));
    assert!(t.sim.set_panda_genes(normal, Gene::Normal, Gene::Normal));
    let bamboo = rdk_sim::world::Stack { item: "minecraft:bamboo".into(), count: 1, max: 64, components: None };
    t.sim.living_by_id_mut(worried).unwrap().equipment[0] = Some(bamboo);
    t.rain(false);
    t.sim.run(5);
    assert!(!t.sim.panda_state(worried).unwrap().sitting);
    t.rain(true);
    t.sim.run(1);
    assert!(t.sim.panda_state(worried).unwrap().sitting);
    for _ in 0..600 {
        t.sim.run(1);
        let s = t.sim.panda_state(worried).unwrap();
        assert!(s.sitting && !s.eating());
    }
    assert!(!t.sim.panda_state(normal).unwrap().sitting);
    t.rain(false);
    t.sim.run(1);
    assert!(!t.sim.panda_state(worried).unwrap().sitting);
}

/// `Fox.tick` and `Fox.SeekShelterGoal`: thunder wakes a fox, and one under the sky heads for
/// shade at once, in a village or not; by a clear day it waits its 100 ticks and, in a village
/// (`ServerLevel.isVillage`), stays out.
#[test]
fn thunder_sends_a_fox_to_shelter() {
    let shelter = |t: &T, f: u64| {
        let i = t.sim.entity_index(f).unwrap();
        t.sim.mob(i).goals.goals.iter().any(|g| g.running && g.goal.name() == "SeekShelterGoal")
    };
    // Whether it ever heads for the shade over the north rows within `ticks`.
    let seeks = |village: bool, thunder: bool, ticks: i32| {
        let mut t = T::new();
        t.sim.set_clock(6000);
        for x in 0..16 {
            for z in 0..5 {
                t.put((x, 4, z), "stone");
            }
        }
        if village {
            t.put((15, 1, 15), "red_bed[facing=north,part=head,occupied=false]");
            let at = Pos::new(15, 1, 15);
            let taken = t.sim.poi_take(|k| k == rdk_sim::PoiType::Home, |_, _, _| true, at, 2);
            assert_eq!(taken, Some(at));
        }
        if thunder {
            t.rain(true);
        }
        let f = mob(&mut t, "fox", [8.5, 1.0, 9.5]);
        (0..ticks).any(|_| {
            t.sim.run(1);
            shelter(&t, f)
        })
    };
    // Its random looks for shade are ten a try: a storm asks every other tick.
    assert!(seeks(false, true, 40), "no shelter from the storm");
    assert!(seeks(true, true, 40), "no shelter from the storm in a village");
    assert!(!seeks(false, false, 40), "no hurry on a clear day");
    assert!(seeks(false, false, 1200), "no shade on a clear day");
    assert!(!seeks(true, false, 1200), "a village is shade enough");
}

/// `BeePollinateGoal.canBeeUse`: no bee sets out for a flower in the rain, and one at it leaves
/// (`canBeeContinueToUse`).
#[test]
fn rain_stops_bees_pollinating() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    t.put((8, 1, 8), "poppy");
    let b = mob(&mut t, "bee", [6.5, 2.0, 8.5]);
    let pollinating = |t: &T| {
        let i = t.sim.entity_index(b).unwrap();
        t.sim.mob(i).goals.goals.iter().any(|g| g.running && g.goal.name() == "BeePollinateGoal")
    };
    let mut started = false;
    for _ in 0..200 {
        t.sim.run(1);
        started |= pollinating(&t);
        if started {
            break;
        }
    }
    assert!(started);
    t.rain(false);
    t.sim.run(2);
    for _ in 0..400 {
        assert!(!pollinating(&t));
        t.sim.run(1);
    }
}

/// `Level.canHaveWeather`: with the overworld in a thunderstorm it neither rains nor thunders in
/// the Nether or the End, and `ServerLevel.advanceWeatherCycle` runs nothing down there.
#[test]
fn only_the_overworld_has_weather() {
    for (dimension, has) in [(Dimension::Overworld, true), (Dimension::TheNether, false), (Dimension::TheEnd, false)] {
        let mut rules = Rules::detect(&data());
        rules.set_dimension(&data(), dimension);
        rules.random_tick_speed = 0;
        rules.advance_weather = true;
        let mut t = T::with(data(), rules);
        t.sim.set_weather(Forecast::Thunder, Some(6000));
        t.sim.set_rain_level(1.0);
        t.sim.set_thunder_level(1.0);
        let before = t.sim.weather().rain_time;
        t.sim.run(1);
        assert_eq!((t.sim.is_raining(), t.sim.is_thundering()), (has, has), "{dimension:?}");
        assert_eq!(before - t.sim.weather().rain_time, has as i32, "{dimension:?}");
    }
}
