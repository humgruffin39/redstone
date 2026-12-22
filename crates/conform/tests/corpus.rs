//! Replays every recorded case in the corpus on the simulator and compares it with the game's trace.
//! No server is needed; record new cases with `cargo test -p rdk-conform --test live -- --ignored`.

use rdk_conform::fuzz::random_case;
use rdk_conform::{Case, compare, contents_differ, corpus_dir, game_data, load_corpus};
use rdk_sim::{ChunkRules, ChunkSystem};

/// Updates draw the directions nothing sets in a world with the redstone experiment. The cases
/// for it must not hang on those draws, or the game would not agree with itself.
#[test]
fn cases_with_experiments_do_not_depend_on_chance() {
    let mut checked = 0;
    for (path, case) in load_corpus(&corpus_dir()).expect("corpus") {
        if case.experiments.is_empty() {
            continue;
        }
        let data = game_data(&case.profile).expect("game data");
        let run = |seed| case.run_sim_drawing(data.clone(), Some(seed)).expect("run");
        let first = run(0);
        assert!(first.issues.is_empty(), "{}: {:?}", path.display(), first.issues);
        assert!(first.events.len() > case.steps.len(), "{}: nothing happens", path.display());
        for seed in 1..30 {
            if let Some(m) = compare(&first.events, &run(seed).events) {
                panic!("{}: {m}", path.display());
            }
        }
        checked += 1;
    }
    assert!(checked > 0);
}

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
        // Contents that are asked for but not recorded are empty.
        let held = case.contents.as_ref().filter(|c| !c.is_empty()).and_then(|c| contents_differ(c, &run.contents));
        let found = compare(trace, &run.events).map(|m| m.to_string()).or(held);
        match (found, &case.drift) {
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

/// Far from the edge of what is loaded a machine cannot tell that chunks load and unload: every
/// recorded case and many random ones run the same with the chunks around them forced.
#[test]
fn cases_run_the_same_among_forced_chunks() {
    let forced: Vec<(i32, i32)> = (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, z))).collect();
    let mut cases: Vec<Case> = load_corpus(&corpus_dir()).expect("corpus").into_iter().map(|(_, c)| c).collect();
    cases.extend((0..150).map(|seed| random_case(seed, "josanism")));
    let mut loaded = std::collections::HashMap::new();
    for case in cases {
        let data = loaded.entry(case.profile.clone()).or_insert_with(|| game_data(&case.profile).expect("game data")).clone();
        let case = case.without_random_ticks();
        let all = case.run_sim(data.clone()).expect("run");
        for system in [ChunkSystem::Vanilla, ChunkSystem::Moonrise] {
            let chunks = Some(ChunkRules { forced: forced.clone(), system: Some(system), ..Default::default() });
            let near = Case { chunks, ..case.clone() }.run_sim(data.clone()).expect("run");
            assert!(!all.events.is_empty() || near.events.is_empty(), "{} {system:?}", case.name);
            if let Some(m) = compare(&all.events, &near.events) {
                panic!("{} {system:?}: {m}", case.name);
            }
        }
    }
}
