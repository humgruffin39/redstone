//! Runs cases on a real bench server: records the corpus's missing traces, and fuzzes the simulator
//! against the game. Slow and needs Java, so ignored by default:
//!
//! `cargo test -p rdk-conform --test live -- --ignored --nocapture`
//!
//! `RDK_FUZZ` sets how many random cases to try (default 100), `RDK_SEED` the first seed.

use rdk_conform::fuzz::{random_case, shrink};
use rdk_conform::{Case, compare, corpus_dir, game_data, load_corpus};
use rdk_real::{Instance, Profile, Server, home};

const PROFILE: &str = "josanism";

fn server() -> Server {
    let home = home();
    let profile = Profile::load(&home, PROFILE).expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    inst.game_data(&mut |m| eprintln!("{m}")).expect("game data");
    Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server")
}

#[test]
#[ignore]
fn record_missing_traces() {
    let mut server = server();
    for (path, mut case) in load_corpus(&corpus_dir()).expect("corpus") {
        if case.trace.is_some() || case.profile != PROFILE {
            continue;
        }
        let run = case.run_real(&mut server).expect("run");
        for i in &run.issues {
            eprintln!("{}: {i}", path.display());
        }
        eprintln!("recorded {} changes for {}", run.events.len(), path.display());
        case.trace = Some(run.events);
        case.save(&path).expect("save");
    }
    server.stop();
}

/// Whether the case disagrees, run on both sides.
fn disagrees(server: &mut Server, case: &Case) -> bool {
    let data = game_data(PROFILE).expect("game data");
    let game = case.run_real(server).expect("real run");
    let sim = case.run_sim(data).expect("sim run");
    compare(&game.events, &sim.events).is_some()
}

#[test]
#[ignore]
fn fuzz_against_the_game() {
    let n: u64 = std::env::var("RDK_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    let first: u64 = std::env::var("RDK_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let mut server = server();
    let mut found = Vec::new();
    for seed in first..first + n {
        let case = random_case(seed, PROFILE);
        if !disagrees(&mut server, &case) {
            continue;
        }
        let mut small = shrink(&case, |c| disagrees(&mut server, c));
        small.trace = Some(small.run_real(&mut server).expect("real run").events);
        let path = corpus_dir().join(format!("fuzz-{seed}.json"));
        small.save(&path).expect("save");
        let sim = small.run_sim(game_data(PROFILE).unwrap()).unwrap();
        eprintln!(
            "seed {seed} disagrees; shrunk to {}:\n{}\n",
            path.display(),
            compare(small.trace.as_ref().unwrap(), &sim.events).unwrap()
        );
        found.push(seed);
    }
    server.stop();
    eprintln!("{} of {n} random cases disagree: {found:?}", found.len());
}
