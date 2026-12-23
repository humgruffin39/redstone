//! Compares how chance spreads what machines do in the real game and on the simulator:
//! see [`rdk_conform::spread`]. For machines `compare_real_machines` leaves `UNSETTLED`.

mod bench_server;

use bench_server::{PROFILE, server};
use rdk_conform::circuits::case_from_volume;
use rdk_conform::fuzz::{filled_case, novel_case};
use rdk_conform::{Case, encode_nbt, game_data};
use rdk_conform::spread::{Runs, Seen};
use rdk_core::nbt::from_snbt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn number(key: &str, or: usize) -> usize {
    std::env::var(key).map_or(or, |v| v.parse().unwrap_or_else(|_| panic!("{key} is no number: {v}")))
}

/// `RDK_MACHINES` is the folder of the schematics, `.rdk/downloads` without it; `RDK_ONLY` keeps
/// files whose path contains it, parts of paths with commas between. Each runs `RDK_RUNS` times in
/// the game (default 40) and `RDK_SIM_RUNS` on the simulator (default 400). `RDK_RECORDS` is a folder
/// to keep the game's runs in, for `judge_recorded_spreads`. After `RDK_MINUTES` in all (default 10)
/// a machine gets only the fewest runs.
#[test]
#[ignore]
fn compare_spreads() {
    let folder = std::env::var_os("RDK_MACHINES").map(PathBuf::from);
    let folder = folder.unwrap_or_else(|| rdk_real::home().join(".rdk").join("downloads"));
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let records = std::env::var_os("RDK_RECORDS").map(PathBuf::from);
    let (runs, sim_runs) = (number("RDK_RUNS", 40), number("RDK_SIM_RUNS", 400));
    let mut files = Vec::new();
    let mut folders = vec![folder.clone()];
    while let Some(d) = folders.pop() {
        for entry in std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display())) {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| ["litematic", "schem", "nbt"].iter().any(|k| e == *k))
                && only.split(',').any(|o| path.to_string_lossy().contains(o))
            {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(!files.is_empty(), "no schematics in {}", folder.display());
    let mut server = server();
    let data = game_data(PROFILE).expect("game data");
    let until = Instant::now() + Duration::from_secs(60 * number("RDK_MINUTES", 10) as u64);
    let mut other = Vec::new();
    for path in &files {
        let name = path.strip_prefix(&folder).unwrap_or(path).display().to_string();
        let s = rdk_schematic::read(path).and_then(|s| rdk_conform::bench::upgrade(&mut server, &s));
        let s = s.unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let case = case_from_volume(&s.volume, &name, PROFILE).expect("case");
        let since = Instant::now();
        let game = Runs::of_game(&case, &mut server, runs, until.saturating_duration_since(since));
        let game = game.unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let took = since.elapsed();
        if let Some(folder) = &records {
            eprintln!("{name}: recorded in {}", game.write(folder).expect("a record").display());
        }
        let since = Instant::now();
        let spread = game.judge(&data, sim_runs).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        eprintln!("{name}: {spread}\n  the game took {took:.0?}, the simulator {:.0?}", since.elapsed());
        if !spread.same() {
            other.push(name);
        }
    }
    server.stop();
    assert!(other.is_empty(), "the simulator spreads these otherwise: {other:?}");
}

/// The machine of `rdk`'s live test `the_real_game_agrees_about_the_machine`: a button, a repeater
/// and a lamp, and a dropper at the edge of the floor that throws one stone up.
fn thrown_at_the_edge() -> Case {
    let mut setup: Vec<_> =
        (0..5).flat_map(|x| (0..2).map(move |z| (x, 0, z, "stone".to_string()))).collect();
    let wire = |x| (x, 1, 0, "redstone_wire[east=side,north=none,power=0,south=none,west=side]".to_string());
    setup.extend([
        (0, 1, 0, "stone_button[face=floor,facing=north,powered=false]".into()),
        wire(1),
        (2, 1, 0, "repeater[delay=2,facing=west,locked=false,powered=false]".into()),
        wire(3),
        (4, 1, 0, "redstone_lamp[lit=false]".into()),
        (4, 1, 1, "dropper[facing=up,triggered=false]".into()),
    ]);
    let mut case: Case = serde_json::from_value(serde_json::json!({
        "name": "thrown at the edge", "profile": PROFILE, "setup": setup,
        "steps": [{ "do": "use", "at": [0, 1, 0] }, { "do": "wait", "ticks": 46 }],
    }))
    .expect("the case");
    let held = from_snbt(r#"{Items:[{Slot:0b,id:"minecraft:stone",count:3}]}"#).expect("the items");
    case.block_entities.push((4, 1, 1, encode_nbt(&held).expect("the items")));
    case
}

/// Whether the stone lies on the floor at the end is chance: its sideways speed is drawn, and it may
/// go over the edge. It has to stay as often on both sides. `RDK_RUNS` is how often the game runs
/// (default 200, or as often as it can in 10 minutes).
#[test]
#[ignore]
fn a_stone_thrown_at_the_edge_stays_as_often() {
    let case = thrown_at_the_edge();
    let data = game_data(PROFILE).expect("game data");
    let mut server = server();
    let game = Runs::of_game(&case, &mut server, number("RDK_RUNS", 200), Duration::from_secs(600)).expect("runs");
    server.stop();
    let stays = |s: &Seen| s.looks.last().is_some_and(|l| l.entities.contains_key("item"));
    let sim: Vec<Seen> = (0..2000).map(|n| Runs::on_simulator(&game.case, &data, n).expect("a run")).collect();
    let (in_game, on_sim) = (game.game.iter().filter(|s| stays(s)).count(), sim.iter().filter(|s| stays(s)).count());
    eprintln!("it stays in {in_game} of {} runs of the game and {on_sim} of 2000 of the simulator", game.game.len());
    for s in game.game.iter().chain(&sim) {
        assert_eq!(s.events, game.game[0].events, "the changes of blocks are not by chance");
    }
    let spread = game.judge(&data, 2000).expect("a comparison");
    eprintln!("{spread}");
    assert!(spread.same());
}

/// Cases of what 26.4.1 brought or changed that hang on chance: random ticks, what drops and flies,
/// and mobs.
fn left_to_chance() -> Vec<Case> {
    type Block = (i32, i32, i32, String);
    let floor = |y: i32, of: &str| -> Vec<Block> {
        (-4..=4).flat_map(|x| (-4..=4).map(move |z| (x, y, z))).map(|(x, y, z)| (x, y, z, of.to_string())).collect()
    };
    let icicles = |x: i32, y: i32, z: i32, long: i32| -> Vec<Block> {
        let thickness = |n: i32| match (long - 1 - n, n) {
            (0, _) => "tip",
            (1, _) => "frustum",
            (_, 0) => "base",
            _ => "middle",
        };
        let one = |n| format!("icicle[attached={},thickness={},vertical_direction=down]", n == 0, thickness(n));
        (0..long).map(|n| (x, y - n, z, one(n))).collect()
    };
    let dispenser = |of: &str| -> (Vec<Block>, Vec<(i32, i32, i32, String)>) {
        let held = format!("{{Items:[{{Slot:0b,{of}}}]}}");
        let mut blocks = floor(0, "stone");
        blocks.push((-3, 1, 0, "dispenser[facing=east,triggered=false]".into()));
        blocks.push((-3, 2, 0, "lever[face=floor,facing=east,powered=false]".into()));
        (blocks, vec![(-3, 1, 0, encode_nbt(&from_snbt(&held).expect("the items")).expect("the items"))])
    };
    let case = |name: &str, setup: Vec<Block>, held: Vec<(i32, i32, i32, String)>, random: i32, steps: serde_json::Value| {
        serde_json::from_value::<Case>(serde_json::json!({
            "name": name, "profile": PROFILE, "setup": setup, "block_entities": held,
            "random_tick_speed": random, "steps": steps,
        }))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let wait = |n: u32| serde_json::json!([{ "do": "wait", "ticks": n }]);
    let pull = |n: u32| serde_json::json!([{ "do": "use", "at": [-3, 2, 0] }, { "do": "wait", "ticks": n }]);
    let mut out = Vec::new();

    let mut b = floor(0, "stone");
    for (x, roof) in [(-4, "packed_ice"), (-2, "packed_ice"), (0, "packed_ice"), (2, "blue_ice")] {
        b.push((x, 9, 0, roof.into()));
        b.extend(icicles(x, 8, 0, if x == -2 { 3 } else { 1 }));
    }
    b.push((0, 6, 0, "stone".into()));
    out.push(case("icicles grow", b, vec![], 4000, wait(400)));

    let mut b = floor(0, "stone");
    for x in [-3, 0, 3] {
        b.push((x, 7, 0, "stone".into()));
        b.extend(icicles(x, 6, 0, 3));
    }
    b.push((-3, 3, 0, "magma_block".into()));
    b.push((1, 6, 0, "glowstone".into()));
    b.push((4, 1, 0, "glowstone".into()));
    b.push((3, 1, 0, "icicle[attached=true,thickness=frustum,vertical_direction=up]".into()));
    b.push((3, 2, 0, "icicle[attached=false,thickness=tip,vertical_direction=up]".into()));
    out.push(case("icicles melt", b, vec![], 400, wait(200)));

    let (mut b, held) = dispenser(r#"id:"minecraft:water_bucket",count:1"#);
    for x in -4..=4 {
        for z in [-1, 1] {
            b.push((x, 1, z, "glass".into()));
        }
    }
    for (x, what) in [(-1, "redstone_wire"), (0, "repeater[facing=east]"), (1, "redstone_torch"), (2, "ice_crystal[facing=up]")] {
        b.push((x, 1, 0, what.into()));
    }
    b.push((3, 1, 0, "icicle[attached=true,vertical_direction=up]".into()));
    out.push(case("water washes parts away", b, held, 0, pull(80)));

    for item in ["ice_ball", "snowball", "arrow", "fire_charge", "wind_charge", "firework_rocket", "stone", "tnt"] {
        let (mut b, held) = dispenser(&format!("id:\"minecraft:{item}\",count:1"));
        b.push((4, 1, 0, "decorated_pot[facing=north]".into()));
        out.push(case(&format!("a dispenser shoots {item}"), b, held, 0, pull(if item == "tnt" { 40 } else { 60 })));
    }

    let disc = r#"{RecordItem:{id:"minecraft:music_disc_11",count:1}}"#;
    let disc = |x| (x, 1, 0, encode_nbt(&from_snbt(disc).expect("a disc")).expect("a disc"));
    let mut b = floor(0, "stone");
    b.push((-2, 1, 0, "jukebox[has_record=true,playlist_mode=true]".into()));
    b.push((-2, 2, 0, "chest".into()));
    b.push((2, 1, 0, "jukebox[has_record=true,playlist_mode=false]".into()));
    let mine = |x| serde_json::json!({ "do": "mine", "at": [x, 1, 0] });
    let steps = serde_json::json!([mine(-2), mine(2), { "do": "wait", "ticks": 40 }]);
    out.push(case("discs pop out", b, vec![disc(-2), disc(2)], 0, steps));

    // A mob in a cell, in the shade.
    let cell = |inside: &str| {
        let mut b = floor(0, "stone");
        for (x, z) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            b.extend((1..=3).map(|y| (x, y, z, "stone".to_string())));
        }
        b.push((0, 4, 0, "stone".into()));
        b.extend((1..=2).map(|y| (0, y, 0, inside.to_string())));
        b
    };
    let summon = |mob: &str, n: u32| {
        serde_json::json!([{ "do": "summon_mob", "at": [0, 1, 0], "mob": mob }, { "do": "wait", "ticks": n }])
    };
    for mob in ["zombie", "husk", "drowned", "skeleton", "cow"] {
        out.push(case(&format!("a {mob} in powder snow"), cell("powder_snow"), vec![], 0, summon(mob, 520)));
    }

    let mut b = floor(0, "brittle_ice[age=0]");
    b.extend(floor(-2, "stone"));
    for k in -4..=4 {
        for (x, z) in [(k, -4), (k, 4), (-4, k), (4, k)] {
            b.extend((1..=2).map(|y| (x, y, z, "glass".to_string())));
        }
    }
    out.push(case("a cow on brittle ice", b, vec![], 0, summon("cow", 200)));

    let mut b = floor(0, "stone");
    for (x, z) in [(-3, -3), (0, 0), (3, 3)] {
        b.push((x, 1, z, "brown_mushroom".into()));
    }
    b.extend(floor(3, "stone"));
    out.push(case("mushrooms spread", b, vec![], 4000, wait(200)));

    let (mut b, held) = dispenser(r#"id:"minecraft:flint_and_steel",count:1"#);
    for (x, y, z) in [(0, 1, 0), (0, 2, 0), (1, 1, 0), (-1, 1, 1), (-2, 1, 2)] {
        b.push((x, y, z, "oak_planks".into()));
    }
    out.push(case("fire burns", b, held, 0, pull(200)));

    let mut b = floor(0, "stone");
    for x in -4..=4 {
        let d = (x + 5).min(7);
        b.push((x, 1, 0, format!("oak_leaves[distance={d},persistent=false]")));
    }
    b.push((-4, 2, 0, "oak_log".into()));
    out.push(case("leaves decay", b, vec![], 200, serde_json::json!([{ "do": "mine", "at": [-4, 2, 0] }, { "do": "wait", "ticks": 200 }])));
    out
}

/// `RDK_ONLY` keeps the cases whose name contains it, parts of names with commas between. Each runs
/// `RDK_RUNS` times in the game (default 40) and ten times as often on the simulator. `RDK_SEEDS`,
/// numbers with commas between, takes those cases of `novel_case` instead, or with `RDK_FILLED=1`
/// of `filled_case`.
#[test]
#[ignore]
fn what_is_left_to_chance_spreads_alike() {
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let runs = number("RDK_RUNS", 40);
    let data = game_data(PROFILE).expect("game data");
    let mut server = server();
    let mut other = Vec::new();
    let filled = std::env::var("RDK_FILLED").is_ok_and(|v| v != "0");
    let make = if filled { filled_case } else { novel_case };
    let cases: Vec<Case> = match std::env::var("RDK_SEEDS") {
        Ok(seeds) => seeds.split(',').map(|s| make(s.parse().expect("a seed"), PROFILE)).collect(),
        Err(_) => left_to_chance(),
    };
    for case in cases.iter().filter(|c| only.split(',').any(|o| c.name.contains(o))) {
        let game = Runs::of_game(case, &mut server, runs, Duration::from_secs(300)).expect("runs");
        let spread = game.judge(&data, 10 * runs).expect("a comparison");
        eprintln!("{}: {spread}", case.name);
        if !spread.same() {
            other.push(case.name.clone());
        }
    }
    server.stop();
    assert!(other.is_empty(), "the simulator spreads these otherwise: {other:?}");
}

/// The simulator runs every one of them, and in each something changes. Which mob comes of which in
/// the snow is no chance, but where their places are may be.
#[test]
fn what_is_left_to_chance_runs_on_the_simulator() {
    let data = game_data(PROFILE).expect("game data");
    for case in left_to_chance() {
        let run = Runs::on_simulator(&case, &data, 1).expect("a run");
        let moves = run.looks.iter().any(|l| (&l.entities, &l.places) != (&run.looks[0].entities, &run.looks[0].places));
        assert!(!run.events.is_empty() || moves, "{}: nothing happens", case.name);
    }
}
