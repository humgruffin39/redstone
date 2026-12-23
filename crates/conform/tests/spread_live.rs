//! Compares how chance spreads what machines do in the real game and on the simulator:
//! see [`rdk_conform::spread`]. For machines `compare_real_machines` leaves `UNSETTLED`.

mod bench_server;

use bench_server::{PROFILE, server};
use rdk_conform::circuits::case_from_volume;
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
