//! Runs every live scenario on the simulator alone, twice with different draws. What a scenario
//! calls exact must not depend on chance, and what it compares as a distribution must agree with
//! itself; else the live test would disagree with a game that is right.

use rdk_conform::bench::World;
use rdk_conform::game_data;
use rdk_conform::report::{Value, compare};
use rdk_conform::scenarios::{ALL, find};

fn agrees_with_itself(name: &str) {
    let scenario = find(name);
    let data = game_data("josanism").expect("game data");
    if name.starts_with("natural_spawning") && data.biomes.is_empty() {
        return; // Game data from before the biomes were dumped.
    }
    let run = |seed: u64| {
        let mut world = World::sim(data.clone(), seed, Vec::new());
        let report = scenario.measure(&mut world);
        assert_eq!(report.rows.last().map(|r| &r.value), Some(&Value::Exact("\"whole\"".into())), "{name}");
        (report, world.take_notes())
    };
    let started = std::time::Instant::now();
    let ((a, notes), (b, _)) = (run(1), run(2));
    let lines = compare(&a, &b);
    for l in &lines {
        eprintln!("{l}");
    }
    eprintln!("{name}: {} rows, {:.1} s a run, notes {notes:?}", lines.len(), started.elapsed().as_secs_f64() / 2.0);
    let bad: Vec<String> = lines.iter().filter(|l| !l.same).map(|l| l.to_string()).collect();
    assert!(!lines.is_empty() && bad.is_empty(), "{name} depends on chance:\n{}", bad.join("\n"));
}

macro_rules! scenarios {
    ($($name:ident),* $(,)?) => {
        $(#[test] fn $name() { agrees_with_itself(stringify!($name)); })*

        #[test]
        fn every_scenario_is_run() {
            let here = [$(stringify!($name)),*];
            assert_eq!(ALL.iter().map(|s| s.name).collect::<Vec<_>>(), here);
        }
    };
}

scenarios!(
    golem_trap,
    hoppers_into_blocks,
    stuck_entities,
    spawners,
    trial_spawners,
    natural_spawning_plains,
    natural_spawning_nether,
    natural_spawning_fortress,
    villager_restock,
    villager_job_site,
    raid,
    bell,
    nether_lava,
    build_limits,
    end_portal_sand,
    command_blocks,
    shulker_box_lid,
    leads,
    vehicle_bounces,
    copper_golem_chests,
);
