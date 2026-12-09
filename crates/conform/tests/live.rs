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

/// How a case compares across the two sides.
#[derive(PartialEq, Debug)]
enum Verdict {
    Agree,
    Disagree,
    /// The game itself runs the case two ways, as when a dropped item lands by chance.
    Random,
}

/// Runs the case twice on the game and once on the simulator.
fn judge(server: &mut Server, case: &Case) -> Verdict {
    let data = game_data(PROFILE).expect("game data");
    let a = case.run_real(server).expect("real run");
    let b = case.run_real(server).expect("real run");
    if a.events != b.events {
        return Verdict::Random;
    }
    let sim = case.run_sim(data).expect("sim run");
    if compare(&a.events, &sim.events).is_some() { Verdict::Disagree } else { Verdict::Agree }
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
    let (mut found, mut random) = (Vec::new(), 0);
    for seed in first..first + n {
        let case = random_case(seed, PROFILE);
        match judge(&mut server, &case) {
            Verdict::Agree => continue,
            Verdict::Random => {
                random += 1;
                continue;
            }
            Verdict::Disagree => {}
        }
        let mut small = shrink(&case, |c| judge(&mut server, c) == Verdict::Disagree);
        small.trace = Some(small.run_real(&mut server).expect("real run").events);
        let path = corpus_dir().join(format!("fuzz-{seed}.json"));
        small.save(&path).expect("save");
        let sim = small.run_sim(game_data(PROFILE).unwrap()).unwrap();
        match compare(small.trace.as_ref().unwrap(), &sim.events) {
            Some(m) => eprintln!(
                "seed {seed} disagrees; shrunk to {}:
{m}
",
                path.display()
            ),
            None => eprintln!("seed {seed} disagrees only sometimes; kept at {}", path.display()),
        }
        found.push(seed);
    }
    server.stop();
    eprintln!(
        "{} of {n} random cases disagree, {random} run differently each time on the game: {found:?}",
        found.len()
    );
}

/// Every schematic file under a folder, sorted.
fn schematics(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if rdk_schematic::Format::from_path(&p).is_some() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Pastes each downloaded machine (`.rdk/downloads`), lets it run, uses its levers and buttons, and
/// compares the game with the simulator. `RDK_ONLY` keeps files whose path contains it; `RDK_SHRINK`
/// shrinks disagreements into corpus cases.
#[test]
#[ignore]
fn compare_real_machines() {
    use rdk_conform::circuits::{case_from_volume, crop, shrink_blocks, upgrade};
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let shrinking = std::env::var("RDK_SHRINK").is_ok();
    let root = home().join(".rdk").join("downloads");
    let files: Vec<_> = schematics(&root).into_iter().filter(|p| p.to_string_lossy().contains(&only)).collect();
    let mut server = server();
    let data = game_data(PROFILE).expect("game data");
    let mut tally = std::collections::BTreeMap::<&str, usize>::new();
    for path in &files {
        let short = path.strip_prefix(&root).unwrap_or(path).display().to_string();
        let s = match rdk_schematic::read(path).and_then(|s| upgrade(&mut server, &s)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("UNREADABLE {short}: {e:#}");
                *tally.entry("unreadable").or_default() += 1;
                continue;
            }
        };
        if s.volume.area.size().y > 200 {
            eprintln!("TOO TALL   {short}");
            *tally.entry("too tall").or_default() += 1;
            continue;
        }
        let case = case_from_volume(&s.volume, &short, PROFILE).expect("case");
        let sim = match case.run_sim(data.clone()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("SIM ERROR  {short}: {e:#}");
                *tally.entry("sim error").or_default() += 1;
                continue;
            }
        };
        let a = case.run_real(&mut server).expect("real run");
        let b = case.run_real(&mut server).expect("real run");
        let blocks = case.setup.len();
        let inputs = case.steps.iter().filter(|s| matches!(s, rdk_conform::Step::Use { .. })).count();
        let mut kinds: Vec<String> = sim.notes.iter().map(|n| n.split(": ").nth(1).unwrap_or(n).to_string()).collect();
        kinds.sort();
        kinds.dedup();
        let notes = if kinds.is_empty() { String::new() } else { format!(" notes: {}", kinds.join("; ")) };
        if a.events != b.events {
            eprintln!("RANDOM     {short} ({blocks} blocks)");
            *tally.entry("random").or_default() += 1;
            continue;
        }
        let Some(m) = compare(&a.events, &sim.events) else {
            eprintln!("AGREE      {short} ({blocks} blocks, {inputs} inputs, {} changes){notes}", a.events.len());
            *tally.entry("agree").or_default() += 1;
            continue;
        };
        *tally.entry("disagree").or_default() += 1;
        let first = m.game.as_ref().or(m.sim.as_ref()).unwrap();
        eprintln!("DISAGREE   {short} ({blocks} blocks, {inputs} inputs){notes}\n{m}");
        if let Some(why) = sim.why.get(m.index).filter(|w| !w.is_empty()) {
            eprint!("  why the simulator did it:\n{}", why.lines().map(|l| format!("    {l}\n")).collect::<String>());
        }
        if !shrinking {
            continue;
        }
        let center = rdk_core::Pos::new(first.2, first.3, first.4);
        let mut fails = |c: &Case| judge(&mut server, c) == Verdict::Disagree;
        let mut small = case.clone();
        for r in [3, 6, 12, 24] {
            let c = crop(&case, center, r);
            if fails(&c) {
                small = c;
                break;
            }
        }
        let small = shrink_blocks(&small, &mut fails);
        let mut small = shrink(&small, &mut fails);
        small.trace = Some(small.run_real(&mut server).expect("real run").events);
        let stem = path
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let out = corpus_dir().join(format!("machine-{stem}.json"));
        small.save(&out).expect("save");
        eprintln!("  shrunk to {} blocks: {}", small.setup.len(), out.display());
    }
    server.stop();
    eprintln!("\n{} machines: {tally:?}", files.len());
}
