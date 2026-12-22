//! Blocks, weather, light, spawns and portals in the Nether and the End against the overworld.
//! Expected values are read from `DimensionTypes.bootstrap` and the code each test names.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{Dimension, MobOptions, PlayerOptions, Precipitation, Rules, Sim};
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

use Dimension::{Overworld, TheEnd, TheNether};

/// A stone floor from -12 to 12 at y 0.
fn sim(dimension: Dimension) -> Sim {
    let mut sim = Sim::new(data(), rules(dimension));
    sim.seed(5);
    for x in -12..=12 {
        for z in -12..=12 {
            put(&mut sim, (x, 0, z), "stone");
        }
    }
    sim
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn set(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.set(Pos::new(at.0, at.1, at.2), s);
}

fn name(sim: &Sim, at: (i32, i32, i32)) -> String {
    sim.data().name(sim.get(Pos::new(at.0, at.1, at.2))).to_string()
}

fn mob(sim: &mut Sim, id: &str, at: [f64; 3]) -> u64 {
    sim.summon_mob(id, at, &MobOptions { no_ai: true, ..Default::default() }).expect("a mob")
}

fn there(sim: &Sim, uid: u64) -> bool {
    sim.entities().iter().any(|e| e.uid == uid && e.alive)
}

/// `LavaFluid`: `isFastLava` makes it lose one level a block instead of two and tick after 10
/// instead of 30.
#[test]
fn lava_runs_farther_and_faster_in_the_nether() {
    for (d, delay, reach) in [(Overworld, 30, 3), (TheNether, 10, 7), (TheEnd, 30, 3)] {
        let mut s = sim(d);
        // A channel along x.
        for x in -1..=10 {
            for z in [-1, 1] {
                put(&mut s, (x, 1, z), "stone");
            }
        }
        put(&mut s, (-1, 1, 0), "stone");
        set(&mut s, (0, 1, 0), "lava[level=0]");
        s.run(delay - 1);
        assert_eq!(name(&s, (1, 1, 0)), "air", "{d:?}");
        s.run(1);
        assert!(name(&s, (1, 1, 0)).starts_with("lava"), "{d:?}");
        s.run(delay * 12);
        assert!(name(&s, (reach, 1, 0)).starts_with("lava"), "{d:?}");
        assert_eq!(name(&s, (reach + 1, 1, 0)), "air", "{d:?}");
    }
}

/// `BucketItem.emptyContents`, `WetSpongeBlock.onPlace` and `IceBlock.playerDestroy`, where
/// `WATER_EVAPORATES`.
#[test]
fn water_evaporates_in_the_nether_alone() {
    for d in Dimension::ALL {
        let dry = d == TheNether;
        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "dispenser[facing=east]");
        let bucket = r#"{Items:[{Slot:0b,id:"minecraft:water_bucket",count:1}]}"#;
        s.load_block_entity(Pos::new(0, 1, 0), from_snbt(bucket).unwrap());
        set(&mut s, (0, 2, 0), "redstone_block");
        s.run(5);
        assert_eq!(name(&s, (1, 1, 0)) == "air", dry, "{d:?}");
        let left = s.block_entity(Pos::new(0, 1, 0)).map(|b| format!("{:?}", b.data)).unwrap_or_default();
        assert!(left.contains("minecraft:bucket"), "{d:?}: the bucket is emptied all the same");

        set(&mut s, (-6, 1, 0), "wet_sponge");
        assert_eq!(name(&s, (-6, 1, 0)), if dry { "sponge" } else { "wet_sponge" }, "{d:?}");

        put(&mut s, (-6, 1, 6), "ice");
        s.mine(Pos::new(-6, 1, 6));
        assert_eq!(name(&s, (-6, 1, 6)), if dry { "air" } else { "water[level=0]" }, "{d:?}");
    }
}

/// `AbstractBedBlock.useWithoutItem` and `RespawnAnchorBlock.useWithoutItem`.
#[test]
fn beds_blow_up_outside_the_overworld_and_anchors_outside_the_nether() {
    for d in Dimension::ALL {
        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "red_bed[facing=north,part=head,occupied=false]");
        put(&mut s, (0, 1, 1), "red_bed[facing=north,part=foot,occupied=false]");
        assert!(s.use_block(Pos::new(0, 1, 1), Dir::North));
        let blown = d != Overworld;
        assert_eq!(!name(&s, (0, 1, 0)).starts_with("red_bed"), blown, "{d:?}");
        assert_eq!(!name(&s, (0, 1, 1)).starts_with("red_bed"), blown, "{d:?}");
        assert_eq!(name(&s, (0, 0, 0)) != "stone", blown, "{d:?}: the floor under it breaks");

        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "straw_bed[facing=north,part=head,occupied=false]");
        put(&mut s, (0, 1, 1), "straw_bed[facing=north,part=foot,occupied=false]");
        assert!(s.use_block(Pos::new(0, 1, 1), Dir::North));
        assert_eq!(name(&s, (0, 1, 0)) == "air" && name(&s, (0, 1, 1)) == "air", blown, "{d:?}");
        assert_eq!(name(&s, (0, 0, 0)), "stone", "{d:?}: a straw bed goes quietly");

        put(&mut s, (5, 1, 0), "respawn_anchor[charges=1]");
        assert!(s.use_block(Pos::new(5, 1, 0), Dir::North));
        assert_eq!(name(&s, (5, 1, 0)).starts_with("respawn_anchor"), d == TheNether, "{d:?}");
    }
}

/// `FireBlock.tick`: `infiniburn` is the dimension's own tag, which holds bedrock in the End.
#[test]
fn fire_never_goes_out_on_bedrock_in_the_end() {
    for d in Dimension::ALL {
        let mut s = sim(d);
        for (x, floor) in [(0, "bedrock"), (6, "netherrack")] {
            put(&mut s, (x, 0, 0), floor);
            set(&mut s, (x, 1, 0), "fire[age=0]");
        }
        s.run(4000);
        assert_eq!(name(&s, (0, 1, 0)).starts_with("fire"), d == TheEnd, "{d:?}");
        assert!(name(&s, (6, 1, 0)).starts_with("fire"), "{d:?}");
    }
}

/// `Level.canHaveWeather`, `ServerLevel.advanceWeatherCycle` and `Level.updateSkyBrightness`.
#[test]
fn the_sky_of_the_nether_and_the_end_stands_still() {
    for d in Dimension::ALL {
        let mut s = sim(d);
        s.set_rain_level(1.0);
        s.set_thunder_level(1.0);
        let over = d == Overworld;
        assert_eq!((s.is_raining(), s.is_thundering()), (over, over), "{d:?}");
        assert_eq!(s.precipitation_at(Pos::new(0, 1, 0)) != Precipitation::None, over, "{d:?}");
        s.set_rain_level(0.0);
        for (clock, day_only) in [(6000, 0), (18000, 11)] {
            s.set_clock(clock);
            // `SKY_LIGHT_LEVEL` is 4 in the Nether and 15 in the End at any time.
            let want = match d {
                Overworld => day_only,
                TheNether => 11,
                TheEnd => 0,
            };
            assert_eq!(s.sky_darken(), want, "{d:?} at {clock}");
        }
        // The moon of tick 96000 is new; without the `moon` timeline it is always full.
        s.set_clock(4 * 24000);
        assert_eq!(s.moon_brightness(), if over { 0.0 } else { 1.0 }, "{d:?}");
    }
}

/// `LevelLightEngine` has no sky engine in the Nether, so it reads 0 there, and the daylight
/// detector has no ticker; in the End the sun's angle stays 0 and the sky at 15.
#[test]
fn a_daylight_detector_reads_the_dimension_s_sky() {
    for (d, sky, noon, night) in [(Overworld, 15, "15", "0"), (TheNether, 0, "0", "0"), (TheEnd, 15, "15", "15")] {
        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "daylight_detector[inverted=false,power=0]");
        assert_eq!(s.sky_light(Pos::new(3, 1, 3)), sky, "{d:?}");
        assert_eq!(s.can_see_sky(Pos::new(3, 1, 3)), sky == 15, "{d:?}");
        for (clock, want) in [(6000, noon), (18000, night)] {
            s.set_clock(clock);
            s.run(21);
            let power = s.data().get(s.get(Pos::new(0, 1, 0)), "power").unwrap().to_string();
            assert_eq!(power, want, "{d:?} at {clock}");
        }
        put(&mut s, (3, 1, 3), "torch");
        assert_eq!(s.block_light(Pos::new(4, 1, 3)), 13, "{d:?}");
    }
}

/// `Monster.isDarkEnoughToSpawn`: in the Nether any block light up to a brightness of 7, with no
/// draw; in the End no block light, and any sky light its one draw lets by.
#[test]
fn monsters_spawn_by_the_dimension_s_light_test() {
    let often = |d: Dimension, torch: i32| {
        let mut s = sim(d);
        for y in 1..=2 {
            put(&mut s, (0, y, 0), "air");
        }
        put(&mut s, (torch, 1, 0), "torch");
        (0..200).filter(|_| s.monster_dark_enough_to_spawn(Pos::new(0, 1, 0))).count()
    };
    assert_eq!(often(TheNether, 7), 200, "a brightness of 7");
    assert_eq!(often(TheNether, 6), 0, "a brightness of 8");
    assert_eq!(often(TheEnd, 7), 0, "no block light at all");
    let sky = often(TheEnd, 40);
    assert!((60..140).contains(&sky), "sky light 15 against nextInt(32): {sky}");
    assert_eq!(often(Overworld, 40), 0, "noon");
}

/// `TeleportRandomlyConsumeEffect`: no higher than `getMinY() + getLogicalHeight() - 1`.
#[test]
fn chorus_fruit_stays_under_the_nether_s_roof() {
    let highest = |d| {
        let mut top = 0.0f64;
        for seed in 0..60 {
            let mut s = sim(d);
            s.seed(seed);
            for x in -9..=9 {
                for z in -9..=9 {
                    put(&mut s, (x, 122, z), "stone");
                    put(&mut s, (x, 127, z), "stone");
                }
            }
            let p = s.add_player([0.5, 123.0, 0.5], &PlayerOptions::default());
            let i = s.entity_index(p).unwrap();
            s.eat_chorus_fruit(i);
            top = top.max(s.entities()[i].pos[1]);
        }
        top
    };
    // `randomTeleport` keeps the fraction of the height drawn above the floor.
    assert!(highest(Overworld) >= 128.0);
    assert!(highest(TheNether) < 124.0);
}

/// `NetherPortalBlock.getPortalDestination` scales x and z by 8 one way and an eighth the other;
/// `EndPortalBlock.getPortalDestination` goes to `END_SPAWN_POINT` or the world's spawn.
#[test]
fn portals_lead_to_the_other_dimension() {
    let near = |x, y, z| Some(Pos::new(x, y, z));
    for (from, portal, to, spot) in [
        (Overworld, "nether_portal[axis=x]", TheNether, near(1, 1, -2)),
        (TheNether, "nether_portal[axis=x]", Overworld, near(84, 1, -92)),
        (TheEnd, "nether_portal[axis=x]", TheNether, near(1, 1, -2)),
        (Overworld, "end_portal", TheEnd, near(100, 50, 0)),
        (TheNether, "end_portal", TheEnd, near(100, 50, 0)),
        (TheEnd, "end_portal", Overworld, None),
    ] {
        let mut s = sim(from);
        for y in 1..=3 {
            put(&mut s, (10, y, -12), portal);
        }
        let pig = mob(&mut s, "minecraft:pig", [10.5, 1.0, -11.5]);
        let rider = mob(&mut s, "minecraft:chicken", [10.5, 1.9, -11.5]);
        assert!(s.start_riding(rider, pig));
        s.run(3);
        assert!(!there(&s, pig) && !there(&s, rider), "{from:?} {portal}");
        let left: Vec<_> = s.take_departed().into_iter().map(|d| (d.uid, d.to, d.near)).collect();
        assert_eq!(left, [(rider, to, spot), (pig, to, spot)], "{from:?} {portal}");
    }
}

/// `EndPortalBlock.entityInside`: a player in the End sees the credits at once.
#[test]
fn a_player_leaving_the_end_sees_the_credits() {
    for d in [Overworld, TheEnd] {
        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "end_portal");
        let p = s.add_player([0.5, 1.3, 0.5], &PlayerOptions::default());
        s.run(3);
        assert!(!there(&s, p));
        assert_eq!(s.notes().iter().any(|n| n.what.contains("credits")), d == TheEnd, "{d:?}");
        assert_eq!(s.take_departed().len(), usize::from(d == Overworld));
    }
}

/// `AbstractPiglin.isConverting`, `Hoglin.isConverting` and `SnowGolem.aiStep`, by the settings
/// `set_dimension` makes.
#[test]
fn piglins_stay_themselves_in_the_nether_and_snow_golems_melt() {
    for d in Dimension::ALL {
        // Each alone, as a zoglin attacks the others.
        for id in ["piglin", "hoglin", "snow_golem"] {
            let mut s = sim(d);
            let uid = s.summon_mob(&format!("minecraft:{id}"), [0.5, 1.0, 0.5], &MobOptions::default()).unwrap();
            s.run(310);
            assert_eq!(there(&s, uid), (d == TheNether) != (id == "snow_golem"), "{d:?} {id}");
        }
    }
}

/// `CompassItem.useOn` keeps the dimension in `lodestone_tracker`.
#[test]
fn a_lodestone_compass_remembers_the_dimension() {
    for d in Dimension::ALL {
        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "lodestone");
        let compass = Stack { item: "minecraft:compass".into(), count: 1, max: 64, components: None };
        let p = s.add_player([0.5, 1.0, 2.5], &PlayerOptions { main_hand: Some(compass), ..Default::default() });
        s.player_use_item_on(p, rdk_sim::Slot::MainHand, Pos::new(0, 1, 0), Dir::South, [0.5, 1.5, 1.0]);
        let held = s.living_by_id(p).unwrap().equipment[rdk_sim::Slot::MainHand as usize].clone().unwrap();
        assert!(held.components.unwrap_or_default().contains(d.id()), "{d:?}");
    }
}

/// `MapItem.update` under a ceiling draws dirt and stone by the place alone, half as far.
#[test]
fn a_map_of_the_nether_shows_noise() {
    let drawn = |d| {
        let mut s = sim(d);
        let map = s.create_map(0, 0, 0, true, false);
        s.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(map.clone()), ..Default::default() });
        for _ in 0..16 {
            s.tick();
        }
        let m = s.map_data(&map).unwrap();
        let colors: std::collections::BTreeSet<u8> = m.colors.iter().map(|c| c >> 2).collect();
        // Straight down from the middle, 70 pixels away being out of half the reach.
        (colors, m.colors.iter().filter(|&&c| c != 0).count())
    };
    let (nether, some) = drawn(TheNether);
    // `MapColor.DIRT` is 10 and `STONE` 11; 0 is what is not drawn.
    assert_eq!(nether, [0, 10, 11].into());
    assert!(some > 10_000 && some < 128 * 128 * 4 / 5, "a circle of radius 64: {some}");
    let (over, all) = drawn(Overworld);
    assert!(over.contains(&11) && !over.contains(&10));
    assert!(all > some, "{all}");
}

/// `ServerPlayer.startSleepInBed` by each dimension's `BedRule`, and
/// `RespawnAnchorBlock.useWithoutItem` where an anchor works.
#[test]
fn a_player_spawns_at_a_bed_or_an_anchor_by_the_dimension() {
    for d in Dimension::ALL {
        let mut s = sim(d);
        s.set_clock(18000);
        put(&mut s, (0, 1, 0), "red_bed[facing=north,part=head,occupied=false]");
        put(&mut s, (0, 1, 1), "red_bed[facing=north,part=foot,occupied=false]");
        let p = s.add_player([1.5, 1.0, 1.5], &PlayerOptions { creative: true, ..Default::default() });
        let at = |s: &Sim| s.living_by_id(p).unwrap().player.as_ref().unwrap().respawn.map(|r| r.pos);
        let main = rdk_sim::Slot::MainHand;
        s.player_use_item_on(p, main, Pos::new(0, 1, 1), Dir::Up, [0.5, 1.5, 1.5]);
        assert_eq!(s.living_by_id(p).unwrap().sleeping.is_some(), d == Overworld, "{d:?}");
        assert_eq!(at(&s), (d == Overworld).then_some(Pos::new(0, 1, 0)), "{d:?}");
        assert_eq!(name(&s, (0, 1, 0)) == "air", d != Overworld, "{d:?}");

        let mut s = sim(d);
        put(&mut s, (0, 1, 0), "respawn_anchor[charges=1]");
        let p = s.add_player([1.5, 1.0, 1.5], &PlayerOptions { creative: true, ..Default::default() });
        s.player_use_item_on(p, main, Pos::new(0, 1, 0), Dir::Up, [0.5, 2.0, 0.5]);
        let at = s.living_by_id(p).unwrap().player.as_ref().unwrap().respawn.map(|r| r.pos);
        assert_eq!(at, (d == TheNether).then_some(Pos::new(0, 1, 0)), "{d:?}");
    }
}

/// `BucketItem.emptyContents` by a player.
#[test]
fn a_player_s_water_evaporates_in_the_nether() {
    for d in Dimension::ALL {
        let mut s = sim(d);
        let bucket = Stack { item: "minecraft:water_bucket".into(), count: 1, max: 1, components: None };
        let p = s.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(bucket), ..Default::default() });
        s.living_by_id_mut(p).unwrap().x_rot = 60.0;
        s.player_use_item(p, rdk_sim::Slot::MainHand);
        let wet = (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, 1, z))).any(|q| name(&s, q).starts_with("water"));
        assert_eq!(wet, d != TheNether, "{d:?}");
        let held = s.living_by_id(p).unwrap().equipment[rdk_sim::Slot::MainHand as usize].clone().unwrap();
        assert_eq!(held.item, "minecraft:bucket", "{d:?}");
    }
}

/// `IceBlock.melt`, by the light of a torch in a random tick.
#[test]
fn ice_melts_into_nothing_in_the_nether() {
    for d in Dimension::ALL {
        let mut r = rules(d);
        r.random_tick_speed = 400;
        let mut s = Sim::new(data(), r);
        s.seed(2);
        put(&mut s, (0, 0, 0), "stone");
        put(&mut s, (1, 0, 0), "stone");
        put(&mut s, (0, 1, 0), "ice");
        put(&mut s, (1, 1, 0), "torch");
        for _ in 0..400 {
            if name(&s, (0, 1, 0)) != "ice" {
                break;
            }
            s.run(1);
        }
        assert_eq!(name(&s, (0, 1, 0)), if d == TheNether { "air" } else { "water[level=0]" }, "{d:?}");
    }
}

/// `PointedDripstoneBlock.getFluidAboveStalactite`: where water evaporates mud holds none, and so
/// never dries to clay.
#[test]
fn mud_stays_mud_in_the_nether() {
    for d in Dimension::ALL {
        let mut r = rules(d);
        r.random_tick_speed = 1000;
        let mut s = Sim::new(data(), r);
        s.seed(3);
        put(&mut s, (0, 5, 0), "mud");
        put(&mut s, (0, 4, 0), "dripstone_block");
        put(&mut s, (0, 3, 0), "pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=false]");
        s.run(300);
        assert_eq!(name(&s, (0, 5, 0)), if d == TheNether { "mud" } else { "clay" }, "{d:?}");
    }
}

/// `NetherPortalBlock.randomTick`: `NETHER_PORTAL_SPAWNS_PIGLIN` is on in the overworld alone.
#[test]
fn piglins_come_through_portals_in_the_overworld_alone() {
    let mut data = load();
    for rule in ["spawn_mobs", "spawn_monsters"] {
        data.settings.game_rules.insert(rule.into(), "true".into());
    }
    data.settings.difficulty = "hard".into();
    let data = Arc::new(data);
    for d in Dimension::ALL {
        let mut r = Rules::detect(&data);
        r.set_dimension(&data, d);
        r.random_tick_speed = 3000;
        let mut s = Sim::new(data.clone(), r);
        s.seed(3);
        for y in 1..=3 {
            put(&mut s, (0, y, 0), "nether_portal[axis=x]");
        }
        let came = (0..6000).any(|_| {
            s.run(1);
            s.notes().iter().any(|n| n.what.contains("zombified piglin comes"))
        });
        assert_eq!(came, d == Overworld, "{d:?}");
    }
}

/// `FallingBlockEntity.teleport`: a falling block that lands in the tick in which it goes to or
/// from the End is there twice, `forceTickAfterTeleportToDuplicate`; here it drops, as nothing
/// takes the place of a portal.
#[test]
fn a_block_landing_in_an_end_portal_is_doubled() {
    for (d, portal) in [(Overworld, "end_portal"), (TheEnd, "end_portal"), (Overworld, "air")] {
        let mut s = sim(d);
        put(&mut s, (0, 1, 0), portal);
        set(&mut s, (0, 30, 0), "sand");
        s.run(3);
        let sand = s.entities()[0].uid;
        while there(&s, sand) {
            s.run(1);
        }
        let left: Vec<u64> = s.take_departed().iter().map(|d| d.uid).collect();
        let items = s.entities().iter().filter(|e| e.alive && matches!(e.kind, rdk_sim::EntityKind::Item { .. })).count();
        let through = portal == "end_portal";
        assert_eq!(left, vec![sand; usize::from(through)], "{d:?} {portal}");
        assert_eq!(items, usize::from(through), "{d:?} {portal}");
        assert_eq!(name(&s, (0, 1, 0)), if through { "end_portal" } else { "sand" });
    }
    // Slow enough to go before it lands, it is not.
    let mut s = sim(Overworld);
    put(&mut s, (0, 1, 0), "end_portal");
    set(&mut s, (0, 3, 0), "sand");
    s.run(60);
    assert_eq!(s.take_departed().len(), 1);
    assert!(s.entities().iter().all(|e| !e.alive));
}

/// `ThrownEnderpearl.canTeleport`: a pearl does not leave the End for the overworld before its
/// player has seen the credits. Another's does, and so does any that goes into the End.
#[test]
fn a_player_s_pearl_stays_in_the_end() {
    for (d, thrower, leaves) in [(TheEnd, "player", false), (TheEnd, "pig", true), (Overworld, "player", true)] {
        let mut s = sim(d);
        for y in 1..=3 {
            put(&mut s, (0, y, 0), "end_portal");
        }
        let owner = match thrower {
            "player" => s.add_player([8.5, 1.0, 0.5], &PlayerOptions::default()),
            _ => mob(&mut s, "minecraft:pig", [8.5, 1.0, 0.5]),
        };
        let pearl = s.summon_ender_pearl([0.5, 3.5, 0.5], [0.0, -0.2, 0.0]);
        assert!(s.set_owner(pearl, Some(owner)));
        s.run(3);
        let left: Vec<u64> = s.take_departed().iter().map(|d| d.uid).collect();
        assert_eq!(left, vec![pearl; usize::from(leaves)], "{d:?} {thrower}");
    }
}
