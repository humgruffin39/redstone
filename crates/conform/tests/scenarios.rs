//! Runs every live scenario on the simulator alone, twice with different draws. What a scenario
//! calls exact must not depend on chance, and what it compares as a distribution must agree with
//! itself; else the live test would disagree with a game that is right.

use rdk_conform::bench::World;
use rdk_conform::game_data;
use rdk_conform::report::{Value, compare};
use rdk_conform::scenarios::{ALL, find};

fn agrees_with_itself(name: &str) {
    let scenario = find(name);
    let data = scenario.data(game_data("josanism").expect("game data"));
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
    nether_portals,
    end_portals,
    command_blocks,
    shulker_box_lid,
    leads,
    vehicle_bounces,
    copper_golem_chests,
    improved_minecarts,
    jukeboxes,
    dispensing,
    dispensed_shots,
    shots,
    by_hand,
    fluids_and_ice,
    icicles,
    plants_and_walls,
    falls,
    landings,
    currents,
    blasts_and_frames,
    cold_and_hot,
    freezing_mobs,
    frostbite_throws,
    ways,
    fed_and_ridden,
    command_lines,
    plates,
    warden_hears,
    thaw_and_flee,
);

/// The game's trace holds what a paste sets (`Level.setBlock` reaches `updatePOIOnBlockStateChange`
/// whatever its flags) and leaves out blocks that were so already.
#[test]
fn a_paste_is_among_the_changes_in_its_place() {
    use rdk_conform::bench::{Setup, at};
    let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
    w.reset(&Setup::new((0, 0, 0), (3, 3, 3))).unwrap();
    w.put(&[(at(0, 0, 0), "stone", ""), (at(0, 0, 0), "stone", ""), (at(9, 0, 0), "stone", "")]).unwrap();
    w.set(at(1, 0, 0), "redstone_block").unwrap();
    w.tick(3).unwrap();
    w.put(&[(at(0, 0, 0), "air", "")]).unwrap();
    let said: Vec<String> = w.changes().unwrap().iter().map(|e| e.to_string()).collect();
    let want = [
        "tick 0 action (0, 0, 0): air -> stone",
        "tick 0 action (1, 0, 0): air -> redstone_block",
        "tick 3 action (0, 0, 0): stone -> air",
    ];
    assert_eq!(said, want);
    assert!(w.changes().unwrap().is_empty());
}

/// The choices the game made on 2026-12-22, nine golems to a row, in the order of the rows.
#[test]
fn copper_golems_pick_the_chests_they_pick_in_the_game() {
    let want = ["nnnnnnnnn", "nnennneee", "ssnssnsns", "wnnnwnwnw", "ssesseees", "wwwwwwwww", "wswswswws"];
    let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
    let report = find("copper_golem_chests").measure(&mut w);
    for (row, want) in report.rows.iter().zip(want) {
        let Value::Exact(got) = &row.value else { panic!("{}", row.what) };
        let got: String = got.split('"').skip(1).step_by(2).map(|s| &s[..1]).collect();
        assert_eq!(got, want, "{}", row.what);
    }
}

/// An item at rest only moves in the ticks its entity id picks (`ItemEntity.tick`). The game's,
/// whose lid had sunk under it, was at 2.16 where one with another id still hung at 2.2.
#[test]
fn an_item_on_a_lid_moves_in_the_ticks_its_entity_id_picks() {
    let height = |id: u64| {
        let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
        w.ids.summoned = [id, id + 1, id + 50, id + 51].into();
        let report = find("shulker_box_lid").measure(&mut w);
        let Value::Track(t) = &report.rows[0].value else { panic!("{}", report.rows[0].what) };
        t[10].expect("the item")[1]
    };
    assert!((height(101) - 2.16).abs() < 1e-6 && (height(103) - 2.2).abs() < 1e-6);
}

/// The game's changes of 2026-12-22 from the end of the first record on. `JukeboxBlock.getTicker`
/// gives a jukebox its ticker as a record goes in, after both hoppers have theirs, so they see
/// themselves unlocked a tick later.
#[test]
fn hoppers_move_on_the_tick_after_a_record_ends() {
    let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
    let report = find("hoppers_into_blocks").measure(&mut w);
    let row = report.rows.iter().find(|r| r.what == "a jukebox passed through: what changes and when").unwrap();
    let Value::Events(events) = &row.value else { panic!("{}", row.what) };
    let said: Vec<String> = events.iter().map(|e| e.to_string()).filter(|e| e.starts_with("tick 144")).collect();
    let wire = |power: u8| format!("redstone_wire[east=none,north=side,power={power},south=side,west=none]");
    let want = [
        "tick 1442 block_entity (24, 2, 0): hopper[enabled=false,facing=down] -> hopper[enabled=true,facing=down]",
        "tick 1442 block_entity (24, 4, 0): hopper[enabled=false,facing=down] -> hopper[enabled=true,facing=down]",
        "tick 1443 block_entity (24, 3, 0): jukebox[has_record=true,playlist_mode=false] -> jukebox[has_record=false,playlist_mode=false]",
        "tick 1444 block_entity (24, 3, 0): jukebox[has_record=false,playlist_mode=false] -> jukebox[has_record=true,playlist_mode=false]",
        "tick 1444 block_entity (24, 2, 0): hopper[enabled=true,facing=down] -> hopper[enabled=false,facing=down]",
        "tick 1444 block_entity (24, 4, 0): hopper[enabled=true,facing=down] -> hopper[enabled=false,facing=down]",
        &format!("tick 1445 block_tick (24, 3, 2): {} -> {}", wire(11), wire(2)),
    ];
    assert_eq!(said, want);
}

/// `CommandBlockEntity.loadAdditional` calls `setAutomatic`, which schedules a tick for a repeating
/// block pasted with `auto`; one pasted without it waits for power.
#[test]
fn a_pasted_automatic_command_block_runs_in_the_next_tick() {
    use rdk_conform::bench::{Setup, at};
    for auto in [false, true] {
        let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
        w.reset(&Setup::new((0, 0, 0), (3, 5, 3))).unwrap();
        let tag = format!(r#"{{Command:"setblock ~ ~3 ~ stone",auto:{}b,TrackOutput:0b}}"#, u8::from(auto));
        w.put(&[(at(1, 1, 1), "repeating_command_block[conditional=false,facing=east]", &tag)]).unwrap();
        w.tick(2).unwrap();
        let said: Vec<String> = w.changes().unwrap().iter().skip(1).map(|e| e.to_string()).collect();
        let want: &[&str] = if auto { &["tick 1 block_tick (1, 4, 1): air -> stone"] } else { &[] };
        assert_eq!(said, want);
    }
}

/// Every traveller is seen beyond the portal and is back where it began at the end.
#[test]
fn what_goes_through_the_portals_comes_back() {
    for (name, there) in [("nether_portals", "the_nether"), ("end_portals", "the_end")] {
        let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
        let report = find(name).measure(&mut w);
        let track = |who: &str, place: &str| {
            let what = format!("the {who} in minecraft:{place}");
            let row = report.rows.iter().find(|r| r.what == what).unwrap_or_else(|| panic!("no {what}"));
            let Value::Track(t) = &row.value else { panic!("{what}") };
            t.clone()
        };
        for who in ["item", "hopper minecart", "pig"] {
            let (home, away) = (track(who, "overworld"), track(who, there));
            assert!(away.iter().flatten().count() > 300, "{name}: {who} {}", away.iter().flatten().count());
            assert!(
                home.last().unwrap().is_some() && away.last().unwrap().is_none(),
                "{name}: {who} {:?}",
                away.last()
            );
        }
    }
}

/// An item takes the ids the game gave it on its ways through, which pick the ticks it creeps to
/// rest in: with two more drawn in between, it moves two ticks before the plain run's.
#[test]
fn an_item_comes_back_with_the_id_the_game_gave_it() {
    let moves = |crossed: Vec<u64>| {
        let mut w = World::sim(game_data("josanism").expect("game data"), 1, Vec::new());
        w.ids.summoned = [240].into();
        w.ids.crossed = [crossed].into();
        let report = find("nether_portals").measure(&mut w);
        let row = report.rows.iter().find(|r| r.what == "the item in minecraft:overworld").expect("the item");
        let Value::Track(t) = &row.value else { panic!("{}", row.what) };
        (392..t.len()).filter(|&i| t[i] != t[i - 1]).take(3).collect::<Vec<_>>()
    };
    assert_eq!(moves(Vec::new()), [393, 397, 401]);
    assert_eq!(moves(vec![241, 242]), [393, 397, 401]);
    assert_eq!(moves(vec![241, 244]), [395, 399, 403]);
}
