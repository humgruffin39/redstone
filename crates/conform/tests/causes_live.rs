//! What led to each change in the real game, against what the simulator says led to it. Needs Java,
//! so ignored by default:
//!
//! `cargo test -p rdk-conform --test causes_live -- --ignored --nocapture --test-threads=1`
//!
//! `RDK_ONLY` keeps corpus cases whose path contains it.

use rdk_conform::bench::causes::{Recorded, compare_causes, record};
use rdk_conform::bench::{Op, Setup, World};
use rdk_conform::{Case, ORIGIN, corpus_dir, game_data, load_corpus};
use rdk_core::Pos;
use rdk_real::{CauseRecord, Ended, Server};
use rdk_sim::{Rules, Step, Via, Wires, describe};
use serde_json::{Value, json};

mod bench_server;
use bench_server::{PROFILE, server, server_with};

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

/// Runs the corpus on both sides and tells where the causes part. The changes must agree, but for
/// the cases marked as known to drift; a difference in causes alone is for a person to look into.
#[test]
#[ignore]
fn causes_in_the_corpus() {
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let data = game_data(PROFILE).expect("game data");
    let mut cases = load_corpus(&corpus_dir()).expect("corpus");
    // The bench does not run cases that leave chunks unloaded.
    cases.retain(|(_, case)| case.profile == PROFILE && case.chunks.is_none());
    cases.retain(|(path, _)| path.to_string_lossy().contains(&only));
    assert!(!cases.is_empty(), "no case in {} has {only:?} in its path", corpus_dir().display());
    // A world has its experiments from its start, so each set of them takes a server.
    cases.sort_by(|a, b| a.1.experiments.cmp(&b.1.experiments));
    let (mut agree, mut causes, mut drift, mut parted) = (0, 0, 0, Vec::new());
    for group in cases.chunk_by(|a, b| a.1.experiments == b.1.experiments) {
        let mut server = server_with(&group[0].1.experiments);
        for (path, case) in group {
            let found = case.explain(&mut server, data.clone()).expect("both runs");
            if found.mismatch.is_some() && case.drift.is_some() {
                drift += 1;
            } else if found.mismatch.is_some() {
                parted.push(path.file_name().expect("a file").to_string_lossy().into_owned());
            } else if found.split.is_some() {
                causes += 1;
            } else {
                agree += 1;
                continue;
            }
            eprintln!("{}:\n{found}", path.display());
        }
        server.stop();
    }
    eprintln!("{agree} cases agree, {causes} part in causes alone, {drift} drift as known, {} part", parted.len());
    assert!(parted.is_empty(), "the changes part in {parted:?}");
}

/// A lever, a repeater and a lamp.
fn lamp() -> (Setup, Vec<Op>) {
    let ops = json!([
        { "do": "fill", "from": [0, 0, 0], "to": [2, 0, 0], "state": "stone" },
        { "do": "set", "at": [0, 1, 0], "state": "lever[face=floor,facing=east]" },
        { "do": "set", "at": [1, 1, 0], "state": "repeater[delay=2,facing=west]" },
        { "do": "set", "at": [2, 1, 0], "state": "redstone_lamp" },
        { "do": "use", "at": [0, 1, 0] },
        { "do": "tick", "n": 10 }
    ]);
    (Setup::new((-2, -1, -2), (4, 4, 2)), serde_json::from_value(ops).expect("ops"))
}

/// Whether every op went as written and the lamp was lit.
fn lit(r: &Recorded) -> bool {
    r.done.iter().all(|d| !d.failed)
        && r.causes.history.changes.iter().any(|c| c.pos == Pos::new(2, 1, 0) && c.to.ends_with("[lit=true]"))
}

/// The ops of [`the_bench_compares_causes`] do what they are for, which needs no server.
#[test]
fn the_ops_compared_light_the_lamp() {
    let (setup, ops) = lamp();
    let mut w = World::sim(game_data(PROFILE).expect("game data"), 1, Vec::new());
    assert!(lit(&record(&mut w, &setup, &ops, 100).expect("run")));
}

/// The same ops on both sides through the bench: a lever, a repeater and a lamp agree down to
/// their causes.
#[test]
#[ignore]
fn the_bench_compares_causes() {
    let (setup, ops) = lamp();
    let mut server = server();
    let mut game = World::game(&mut server, game_data(PROFILE).expect("game data"));
    let found = compare_causes(&mut game, &setup, &ops, 100).expect("both runs");
    eprintln!("gaps: {:?}", found.game.causes.gaps);
    if let Some(s) = found.split {
        panic!("{s}");
    }
    assert!(lit(&found.game) && lit(&found.sim));
    server.stop();
}

/// Devices whose parts change first and tell their neighbours after, each with the block at its
/// end and the changed blocks that lead back from there.
fn tellers(wires: Wires) -> Vec<(&'static str, Setup, Vec<Op>, Vec<Pos>)> {
    let setup = || Setup::new((-3, -1, -3), (8, 5, 3));
    let floor = json!({ "do": "fill", "from": [-1, 0, -1], "to": [6, 0, 1], "state": "stone" });
    let set = |x: i32, y: i32, z: i32, state: &str| json!({ "do": "set", "at": [x, y, z], "state": state });
    let lever = |z: i32| set(0, 1, z, "lever[face=floor,facing=east]");
    let device = |parts: Vec<Value>, clicked: [i32; 3]| -> Vec<Op> {
        let mut ops = vec![floor.clone()];
        ops.extend(parts);
        ops.push(json!({ "do": "use", "at": clicked }));
        ops.push(json!({ "do": "tick", "n": 12 }));
        serde_json::from_value(json!(ops)).expect("ops")
    };
    let row = |xs: &[i32]| xs.iter().map(|x| Pos::new(*x, 1, 0)).collect::<Vec<_>>();
    let mut wire = vec![lever(0)];
    wire.extend((1..=4).map(|x| set(x, 1, 0, "redstone_wire")));
    wire.push(set(5, 1, 0, "redstone_lamp"));
    // Alternate Current sets all of its wires on the lever's update.
    let through = if wires == Wires::Vanilla { row(&[5, 4, 3, 2, 1, 0]) } else { row(&[5, 4, 0]) };
    let past = |part: &str| vec![lever(0), set(1, 1, 0, part), set(2, 1, 0, "stone"), set(3, 1, 0, "redstone_lamp")];
    let mut rails: Vec<Value> = (0..4).map(|x| set(x, 1, 0, "powered_rail[shape=east_west]")).collect();
    rails.push(lever(1));
    let mut railed = row(&[3, 2, 1, 0]);
    railed.push(Pos::new(0, 1, 1));
    vec![
        ("wire", setup(), device(wire, [0, 1, 0]), through),
        ("repeater", setup(), device(past("repeater[facing=west]"), [0, 1, 0]), row(&[3, 1, 0])),
        ("comparator", setup(), device(past("comparator[facing=west]"), [0, 1, 0]), row(&[3, 1, 0])),
        ("rails", setup(), device(rails, [0, 1, 1]), railed),
    ]
}

/// The changed blocks of the chain of the last change at `at`, latest first.
fn way_back(r: &Recorded, at: Pos) -> Vec<Pos> {
    let chain = r.causes.history.why_changed(at, None).expect("the change");
    eprintln!("{}", describe(&chain));
    let first = chain.last().expect("a step");
    assert_eq!((first.via, first.what.as_str()), (Via::Player, "a player clicks"));
    chain.iter().filter(|s| s.what.contains(" -> ")).map(|s| s.pos).collect()
}

/// An update goes back to the block that sent it, also when that block had already changed.
#[test]
fn updates_go_back_to_their_sender_on_the_simulator() {
    let data = game_data(PROFILE).expect("game data");
    for (name, setup, ops, back) in tellers(Rules::detect(&data).wires) {
        let r = record(&mut World::sim(data.clone(), 1, Vec::new()), &setup, &ops, 100).expect("run");
        assert_eq!(way_back(&r, back[0]), back, "{name}");
    }
}

/// [`updates_go_back_to_their_sender_on_the_simulator`] in the game, whose record must agree.
#[test]
#[ignore]
fn updates_go_back_to_their_sender_in_the_game() {
    let data = game_data(PROFILE).expect("game data");
    let mut server = server();
    for (name, setup, ops, back) in tellers(Rules::detect(&data).wires) {
        let mut game = World::game(&mut server, data.clone());
        let found = compare_causes(&mut game, &setup, &ops, 100).expect("both runs");
        assert_eq!(way_back(&found.game, back[0]), back, "{name}");
        if let Some(s) = found.split {
            panic!("{name}: {s}");
        }
    }
    server.stop();
}
