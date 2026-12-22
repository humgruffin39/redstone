//! An overworld, a Nether and an End of one server ticking together, as
//! `MinecraftServer.tickChildren` runs them.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Area, BlockState, Entity, Pos, Volume};
use rdk_sim::{Dimension, Levels, MobOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

use Dimension::{Overworld, TheEnd, TheNether};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

fn levels() -> Levels {
    let mut levels = Levels::new(data(), Rules::detect(&data()));
    levels.seed(5);
    levels
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn run(sim: &mut Sim, command: &str) {
    assert_eq!(sim.run_command(Pos::new(0, 1, 0), command), [], "{command}");
}

fn floor(sim: &mut Sim, block: &str) {
    for x in -12..=12 {
        for z in -12..=12 {
            put(sim, (x, 0, z), block);
        }
    }
}

fn name(sim: &Sim, at: (i32, i32, i32)) -> String {
    sim.data().name(sim.get(Pos::new(at.0, at.1, at.2))).to_string()
}

/// Grass, crops and wandering mobs, which draw from the level's and the mobs' generators.
fn busy(sim: &mut Sim) {
    floor(sim, "grass_block");
    for x in -5..=5 {
        put(sim, (x, 0, 4), "farmland[moisture=7]");
        put(sim, (x, 1, 4), "wheat[age=0]");
        put(sim, (x, 0, -4), "dirt");
    }
    for id in ["minecraft:pig", "minecraft:chicken", "minecraft:villager"] {
        sim.summon_mob(id, [0.5, 1.0, 0.5], &MobOptions::default()).expect("a mob");
    }
}

/// Everything there is to see in a level.
fn seen(sim: &Sim) -> (Vec<(Pos, String)>, Vec<String>) {
    let mut blocks: Vec<_> = sim.blocks().map(|(p, s)| (p, sim.data().name(s).to_string())).collect();
    blocks.sort_by_key(|(p, _)| (p.x, p.y, p.z));
    (blocks, sim.entities().iter().map(|e| format!("{} {:?} {:?}", e.uid, e.pos, e.vel)).collect())
}

/// What happens in the other levels leaves the overworld as a level on its own.
#[test]
fn the_overworld_runs_as_it_does_alone() {
    let mut alone = Sim::new(data(), Rules::detect(&data()));
    alone.seed(5);
    busy(&mut alone);
    let mut levels = levels();
    busy(levels.level(Overworld));
    busy(levels.level(TheNether));
    busy(levels.level(TheEnd));
    for _ in 0..600 {
        alone.tick();
        levels.tick();
    }
    assert_eq!(seen(levels.level(Overworld)), seen(&alone));
    // The levels do not repeat each other's draws.
    let nether = seen(levels.level(TheNether)).1;
    let end = seen(levels.level(TheEnd)).1;
    let place = |l: &[String]| l.iter().map(|s| s.split_once(' ').unwrap().1.to_string()).collect::<Vec<_>>();
    assert_ne!(place(&nether), place(&end));
}

/// `ServerLevel.tickTime` runs in the overworld only, and the other levels read its game time:
/// a repeater in the Nether takes as long as one in the overworld.
#[test]
fn the_game_time_advances_once_a_tick() {
    let mut levels = levels();
    for d in [Overworld, TheNether, TheEnd] {
        let sim = levels.level(d);
        floor(sim, "stone");
        put(sim, (1, 1, 0), "repeater[facing=west,delay=4]");
        put(sim, (2, 1, 0), "redstone_wire");
        let block = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
        sim.set(Pos::new(0, 1, 0), block);
    }
    for t in 1..=8 {
        levels.tick();
        for d in [Overworld, TheNether, TheEnd] {
            let sim = levels.level(d);
            assert_eq!((sim.game_time(), sim.ticks_run()), (t, t), "{d:?}");
            assert_eq!(name(sim, (1, 1, 0)).contains("powered=true"), t == 8, "{d:?} at {t}");
        }
    }
}

/// `MinecraftServer` holds the game rules, the clocks, the scoreboard and `WeatherData`; the rain
/// level and the border are the level's own.
#[test]
fn the_server_s_state_is_seen_in_every_level() {
    let mut levels = levels();
    let nether = levels.level(TheNether);
    run(nether, "gamerule random_tick_speed 0");
    run(nether, "scoreboard objectives add seen dummy");
    run(nether, "scoreboard players set someone seen 7");
    run(nether, "time of minecraft:overworld set 18000");
    run(nether, "weather thunder 6000");
    let overworld = levels.level(Overworld);
    assert_eq!(overworld.rules().random_tick_speed, 0);
    assert_eq!(overworld.score("someone", "seen"), Some(7));
    assert_eq!(overworld.clock(), 18000);
    levels.tick();
    let overworld = levels.level(Overworld);
    assert_eq!(overworld.clock(), 18001);
    assert!(overworld.weather().thundering);
    assert_eq!(overworld.weather().rain_level, 0.01);
    // `canHaveWeather` is false there, so its rain level never moves.
    assert_eq!(levels.level(TheNether).weather().rain_level, 0.0);
    assert_eq!(levels.level(TheNether).clock(), 18001);
}

/// Causes are kept once for all levels, and so is how many of them were let go.
#[test]
fn causes_let_go_in_one_level_are_gone_in_all() {
    let mut levels = levels();
    let sim = levels.level(Overworld);
    sim.trace_causes(true);
    run(sim, "setblock 0 1 0 stone");
    sim.forget_causes(0);
    let nether = levels.level(TheNether);
    nether.watch(vec![Area::new(Pos::ZERO, Pos::new(9, 9, 9))]);
    run(nether, "setblock 3 1 3 stone");
    let id = nether.take_changes()[0].cause.expect("a traced change");
    assert_eq!(nether.why(id)[0].pos, Pos::new(3, 1, 3));
    assert_eq!(levels.level(Overworld).why(id)[0].pos, Pos::new(3, 1, 3));
}

/// `ServerFunctionManager.getGameLoopSender` stands in the overworld, whichever level is looked
/// at when the tick runs.
#[test]
fn tick_functions_run_in_the_overworld() {
    let mut levels = levels();
    for d in [Overworld, TheNether, TheEnd] {
        floor(levels.level(d), "stone");
    }
    let sim = levels.level(TheNether);
    sim.add_function("test:mark", "setblock 0 5 0 gold_block").unwrap();
    sim.add_function_tag("minecraft:tick", &["test:mark"]);
    levels.tick();
    assert_eq!(levels.current().dimension(), TheNether);
    assert_eq!(name(levels.level(TheNether), (0, 5, 0)), "air");
    assert_eq!(name(levels.level(Overworld), (0, 5, 0)), "gold_block");
}

/// A build goes into any level with its block entities and entities, from the corner given.
#[test]
fn builds_are_placed_in_each_level() {
    let mut build = Volume::new(Area::new(Pos::new(5, 5, 5), Pos::new(6, 6, 5)));
    build.set(Pos::new(5, 5, 5), "stone".parse().unwrap());
    build.set(Pos::new(6, 5, 5), "barrel[facing=up,open=false]".parse().unwrap());
    let tag = from_snbt("{Items:[{Slot:0b,id:\"minecraft:stick\",count:3}]}").unwrap();
    build.block_entities.insert(Pos::new(6, 5, 5), tag);
    let nbt = from_snbt("{NoAI:1b,Health:7.0f,UUID:[I;1,2,3,4]}").unwrap();
    build.entities.push(Entity { id: "pig".into(), pos: [5.5, 6.0, 5.5], uuid: None, nbt: Some(nbt) });
    // A frame on the stone's west side, saved elsewhere.
    let nbt = from_snbt("{Facing:4b,Pos:[4.96875d,5.5d,5.5d],block_pos:[I;4,5,5]}").unwrap();
    build.entities.push(Entity { id: "item_frame".into(), pos: [4.96875, 5.5, 5.5], uuid: None, nbt: Some(nbt) });
    let mut levels = levels();
    for d in [Overworld, TheNether, TheEnd] {
        let ids = levels.level(d).place_volume(&build, Pos::new(-3, 70, 8)).unwrap();
        let sim = levels.level(d);
        assert_eq!(sim.data().name(sim.get(Pos::new(-3, 70, 8))), "stone");
        let barrel = sim.block_entity_data(Pos::new(-2, 70, 8)).unwrap();
        assert!(matches!(path(&barrel, &["Items"]), Some(Nbt::List(l)) if l.len() == 1), "{barrel:?}");
        let [pig, frame] = ids[..] else { panic!("{ids:?}") };
        let e = sim.entities().iter().find(|e| e.uid == pig).unwrap();
        assert_eq!(e.pos, [-2.5, 71.0, 8.5]);
        assert_eq!(path(&sim.entity_data(pig).unwrap(), &["Health"]), Some(&Nbt::Float(7.0)));
        let saved = sim.entity_data(frame).unwrap();
        let Some(Nbt::IntArray(block)) = path(&saved, &["block_pos"]) else { panic!("{saved:?}") };
        assert_eq!(block[..], [-4, 70, 8]);
        // One file placed twice gives entities of their own.
        let file = from_snbt("[I;1,2,3,4]").unwrap();
        assert_ne!(path(&sim.entity_data(pig).unwrap(), &["UUID"]), Some(&file));
    }
    build.set(Pos::new(5, 6, 5), "no_such_block".parse().unwrap());
    assert!(levels.level(Overworld).place_volume(&build, Pos::new(0, 0, 0)).is_err());
    assert_eq!(levels.level(Overworld).get(Pos::new(0, 0, 0)), levels.level(Overworld).get(Pos::new(0, 99, 0)));
}

/// The game rules of the server, `max_minecart_speed` among them, hold in every level.
#[test]
fn the_minecart_experiment_holds_in_every_level() {
    let data = data();
    let mut rules = Rules::detect(&data);
    (rules.minecart_improvements, rules.max_minecart_speed) = (true, 33);
    let mut plain = Rules::detect(&data);
    plain.set_dimension(&data, Dimension::TheNether);
    let mut end = Rules::detect(&data);
    end.set_dimension(&data, Dimension::TheEnd);
    let mut l = Levels::with_rules(data, [rules, plain, end]);
    for d in [Dimension::TheNether, Dimension::TheEnd] {
        let r = l.level(d).rules();
        assert_eq!((r.minecart_improvements, r.max_minecart_speed), (true, 33));
    }
}
