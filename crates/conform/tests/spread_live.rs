//! Compares how chance spreads what machines do in the real game and on the simulator:
//! see [`rdk_conform::spread`]. For machines `compare_real_machines` leaves `UNSETTLED`.

mod bench_server;

use bench_server::{PROFILE, server};
use rdk_conform::circuits::case_from_volume;
use rdk_conform::game_data;
use rdk_conform::spread::Runs;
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
