//! Judges the simulator by the runs of the game `compare_real_machines` and `compare_spreads` kept,
//! with no server.

use rdk_conform::chance::Verdict;
use rdk_conform::game_data;
use rdk_conform::record::Record;
use rdk_conform::spread::Runs;
use std::path::PathBuf;

/// The files in the folder `RDK_RECORDS` that end in `ending`; `RDK_ONLY` keeps those whose name
/// contains it.
fn records(ending: &str) -> Vec<PathBuf> {
    let folder = std::env::var("RDK_RECORDS").expect("RDK_RECORDS, a folder of records");
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let entries = std::fs::read_dir(&folder).expect("the folder");
    let mut paths: Vec<_> = entries.map(|e| e.expect("an entry").path()).collect();
    paths.retain(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.ends_with(ending) && only.split(',').any(|o| name.contains(o))
    });
    paths.sort();
    assert!(!paths.is_empty(), "no records in {folder}");
    paths
}

#[test]
#[ignore]
fn judge_recorded_machines() {
    let paths = records(".json");
    let mut wrong = 0;
    for path in &paths {
        let record = Record::read(path).expect("a record");
        let data = game_data(&record.case.profile).expect("game data");
        let ruling = record.judge(&data).expect("ruling");
        wrong += usize::from(ruling.verdict == Verdict::Disagree);
        eprintln!(
            "{:?} {} ({} runs of the game)\n{}",
            ruling.verdict,
            record.case.name,
            record.runs.len(),
            ruling.said
        );
    }
    assert_eq!(wrong, 0, "of {} records, the simulator disagrees with these", paths.len());
}

/// `RDK_RECORDS` is the folder of what `compare_spreads` kept, `RDK_ONLY` as above, and
/// `RDK_SIM_RUNS` how often the simulator runs each case (default 400).
#[test]
#[ignore]
fn judge_recorded_spreads() {
    let runs = std::env::var("RDK_SIM_RUNS").map_or(400, |v| v.parse().expect("RDK_SIM_RUNS, a number"));
    let paths = records(".spread.json.gz");
    let mut other = Vec::new();
    for path in &paths {
        let game = Runs::read(path).expect("runs");
        let data = game_data(&game.case.profile).expect("game data");
        let spread = game.judge(&data, runs).expect("a comparison");
        eprintln!("{}: {spread}", game.case.name);
        if !spread.same() {
            other.push(game.case.name);
        }
    }
    assert!(other.is_empty(), "the simulator spreads these otherwise: {other:?}");
}
