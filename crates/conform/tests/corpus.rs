//! Replays every recorded case in the corpus on the simulator and compares it with the game's trace.
//! No server is needed; record new cases with `cargo test -p rdk-conform --test live -- --ignored`.

use rdk_conform::{compare, corpus_dir, game_data, load_corpus};

#[test]
fn the_simulator_matches_the_recorded_game() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for (path, case) in load_corpus(&corpus_dir()).expect("corpus") {
        let Some(trace) = &case.trace else { continue };
        let data = game_data(&case.profile).expect("game data");
        let run = case.run_sim(data).expect("run");
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        checked += 1;
        match (compare(trace, &run.events), &case.drift) {
            (None, None) | (Some(_), Some(_)) => {}
            (Some(m), None) => {
                let notes = if run.notes.is_empty() { String::new() } else { format!("\n  notes: {:?}", run.notes) };
                failures.push(format!("{file} ({}): {m}{notes}", case.name));
            }
            (None, Some(why)) => failures.push(format!("{file}: now matches the game; remove its drift mark ({why})")),
        }
    }
    assert!(failures.is_empty(), "{} of {checked} cases disagree:\n\n{}", failures.len(), failures.join("\n\n"));
}
