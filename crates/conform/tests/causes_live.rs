//! What led to each change in the real game, against what the simulator says led to it. Needs Java,
//! so ignored by default:
//!
//! `cargo test -p rdk-conform --test causes_live -- --ignored --nocapture --test-threads=1`
//!
//! `RDK_ONLY` keeps corpus cases whose path contains it.

use rdk_conform::{Case, ORIGIN, corpus_dir, game_data, load_corpus};
use rdk_core::Pos;
use rdk_real::{CauseRecord, Ended, Instance, Profile, Server, home};
use rdk_sim::{Step, Via, describe};
use serde_json::{Value, json};

const PROFILE: &str = "josanism";

fn server() -> Server {
    let home = home();
    let profile = Profile::load(&home, PROFILE).expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    inst.game_data(&mut |m| eprintln!("{m}")).expect("game data");
    Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server")
}

fn case(setup: Value, steps: Value, random: i32) -> Case {
    let case = json!({
        "name": "causes", "profile": PROFILE, "setup": setup, "steps": steps, "random_tick_speed": random
    });
    serde_json::from_value(case).expect("case")
}

/// The case's record in the game, which must hold a change that `made` picks.
fn chain(server: &mut Server, name: &str, case: &Case, made: impl Fn(Pos, &str) -> bool) -> Vec<Step> {
    let run = case.run_real_with(server, true).expect("real run");
    let record = run.causes.expect("causes");
    eprintln!("{name}: {} steps, {} changes, gaps {:?}", record.history.steps.len(), run.events.len(), record.gaps);
    let changes = &record.history.changes;
    assert_eq!((record.ended, changes.len()), (Ended::Taken, run.events.len()), "{name}: every traced change is there");
    for (c, e) in changes.iter().zip(&run.events) {
        assert_eq!((c.tick, c.phase.name(), c.to.as_str()), (e.0, e.1.as_str(), e.6.as_str()), "{name}: {e}");
    }
    let c = changes.iter().rfind(|c| made(c.pos, &c.to)).unwrap_or_else(|| panic!("{name}: no such change"));
    let chain = record.history.chain(c.step.unwrap_or_else(|| panic!("{name}: {c} has no cause")));
    eprintln!("{}", describe(&chain));
    chain
}

fn has(chain: &[Step], via: Via, what: &str) -> bool {
    chain.iter().any(|s| s.via == via && s.what.starts_with(what))
}

/// Each way a change can come about is recorded, with the way back to where it started.
#[test]
#[ignore]
fn the_game_records_every_kind_of_cause() {
    let mut server = server();
    let s = &mut server;

    let lever = json!([
        [0, 1, 0, "lever[face=floor,facing=east,powered=false]"],
        [0, 0, 0, "stone"],
        [1, 0, 0, "stone"],
        [2, 0, 0, "stone"],
        [1, 1, 0, "repeater[delay=1,facing=west,locked=false,powered=false]"],
        [2, 1, 0, "piston[extended=false,facing=up]"]
    ]);
    let c = case(lever, json!([{ "do": "use", "at": [0, 1, 0] }, { "do": "wait", "ticks": 12 }]), 0);
    let why = chain(s, "piston", &c, |p, to| p == Pos::new(2, 1, 0) && to.contains("extended=true"));
    assert!(has(&why, Via::Queued, "block event"), "{why:?}");
    assert!(has(&why, Via::Scheduled, "scheduled tick of repeater"), "{why:?}");
    assert_eq!(why.last().map(|s| s.via), Some(Via::Player), "{why:?}");

    let sand = json!([[0, 0, 0, "stone"], [0, 4, 0, "stone"], [0, 5, 0, "sand"]]);
    let c = case(sand, json!([{ "do": "mine", "at": [0, 4, 0] }, { "do": "wait", "ticks": 40 }]), 0);
    let why = chain(s, "falling sand", &c, |p, to| p.y == 1 && to == "sand");
    assert!(has(&why, Via::Entity, "tick of the entity falling_block"), "{why:?}");
    assert!(why.iter().any(|s| s.what == "scheduled tick of sand"), "{why:?}");
    assert_eq!(why.last().map(|s| s.via), Some(Via::Player), "{why:?}");

    let ore = json!([[0, 0, 0, "stone"], [0, 1, 0, "redstone_ore[lit=true]"]]);
    let c = case(ore, json!([{ "do": "wait", "ticks": 60 }]), 3000);
    let why = chain(s, "ore", &c, |_, to| to.contains("lit=false"));
    assert!(has(&why, Via::Random, "random tick of redstone_ore"), "{why:?}");

    let detector = json!([[0, 0, 0, "stone"], [0, 1, 0, "daylight_detector[inverted=false,power=0]"]]);
    let c = case(detector, json!([{ "do": "wait", "ticks": 45 }]), 0);
    let why = chain(s, "detector", &c, |_, to| to.starts_with("daylight_detector"));
    assert!(has(&why, Via::BlockEntity, "block entity tick"), "{why:?}");
    server.stop();
}

/// A command's changes name it, and a record that is cut short says so.
#[test]
#[ignore]
fn commands_and_limits_show_in_the_record() {
    let mut server = server();
    let (lo, hi) = (ORIGIN, ORIGIN + Pos::new(3, 3, 3));
    let set = |server: &mut Server, block: &str| {
        let line = format!("setblock {} {} {} {block}", lo.x, lo.y, lo.z);
        server.call("command", json!({ "cmd": line })).expect("command");
    };
    set(&mut server, "air");
    server.start_causes(&[[lo, hi]], 10, None).expect("start");
    set(&mut server, "stone");
    let record: CauseRecord = server.take_causes().expect("take");
    let why = record.history.why_changed(lo, None).expect("the change");
    assert!(why.iter().any(|s| s.via == Via::Command && s.what.contains("setblock")), "{why:?}");

    server.start_causes(&[[lo, hi]], 1000, Some(4)).expect("start");
    for block in ["air", "stone", "air", "stone", "air"] {
        set(&mut server, block);
    }
    let record = server.take_causes().expect("take");
    assert_eq!((record.ended, record.history.cut.is_some()), (Ended::Limit, true));
    assert!(record.history.steps.len() <= 4, "{}", record.history.steps.len());
    server.stop();
}

/// Runs the corpus on both sides and tells where the causes part. Only the changes must agree:
/// a difference in causes alone is for a person to look into.
#[test]
#[ignore]
fn causes_in_the_corpus() {
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let data = game_data(PROFILE).expect("game data");
    let mut server = server();
    let (mut agree, mut causes, mut changes) = (0, 0, 0);
    for (path, case) in load_corpus(&corpus_dir()).expect("corpus") {
        if case.profile != PROFILE || !path.to_string_lossy().contains(&only) {
            continue;
        }
        let found = case.explain(&mut server, data.clone()).expect("both runs");
        if found.mismatch.is_some() {
            changes += 1;
        } else if found.split.is_some() {
            causes += 1;
        } else {
            agree += 1;
            continue;
        }
        eprintln!("{}:\n{found}", path.display());
    }
    server.stop();
    eprintln!("{agree} cases agree, {causes} part in causes alone, {changes} part in their changes");
}

/// The same ops on both sides through the bench: a lever, a repeater and a lamp agree down to
/// their causes.
#[test]
#[ignore]
fn the_bench_compares_causes() {
    use rdk_conform::bench::{Op, Setup, World, causes::compare_causes};
    let ops: Vec<Op> = serde_json::from_value(json!([
        { "do": "fill", "from": [0, 0, 0], "to": [2, 0, 0], "state": "stone" },
        { "do": "set", "at": [0, 1, 0], "state": "lever[face=floor,facing=east]" },
        { "do": "set", "at": [1, 1, 0], "state": "repeater[delay=2,facing=west]" },
        { "do": "set", "at": [2, 1, 0], "state": "redstone_lamp" },
        { "do": "use", "at": [0, 1, 0] },
        { "do": "wait", "ticks": 10 }
    ]))
    .expect("ops");
    let mut server = server();
    let mut game = World::game(&mut server, game_data(PROFILE).expect("game data"));
    let found = compare_causes(&mut game, &Setup::new((-2, -1, -2), (4, 4, 2)), &ops, 100).expect("both runs");
    eprintln!("gaps: {:?}", found.game.causes.gaps);
    if let Some(s) = found.split {
        panic!("{s}");
    }
    server.stop();
}
