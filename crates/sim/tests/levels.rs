//! An overworld, a Nether and an End of one server ticking together, as
//! `MinecraftServer.tickChildren` runs them.

use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Pos};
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
