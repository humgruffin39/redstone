//! Judges the simulator by the runs of the game `compare_real_machines` kept, with no server.

use rdk_conform::chance::Verdict;
use rdk_conform::game_data;
use rdk_conform::record::Record;

/// `RDK_RECORDS` is the folder of the records, and `RDK_ONLY` keeps those whose file name contains it.
#[test]
#[ignore]
fn judge_recorded_machines() {
    let folder = std::env::var("RDK_RECORDS").expect("RDK_RECORDS, a folder of records");
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let mut paths: Vec<_> =
        std::fs::read_dir(&folder).expect("the folder").map(|e| e.expect("an entry").path()).collect();
    paths.retain(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.ends_with(".json") && only.split(',').any(|o| name.contains(o))
    });
    paths.sort();
    assert!(!paths.is_empty(), "no records in {folder}");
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
