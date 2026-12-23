//! Runs cases on a real bench server: records the corpus's missing traces, and fuzzes the simulator
//! against the game. Slow and needs Java, so ignored by default:
//!
//! `cargo test -p rdk-conform --test live -- --ignored --nocapture --test-threads=1`
//!
//! A name after the `--` runs that test alone, as in `-- golem_trap --exact --ignored --nocapture`.
//!
//! `chunks::chunks_that_load_and_unload_match_the_game` needs a profile without mods that change how
//! chunks load, such as C2ME: `RDK_PROFILE` names one.
//!
//! `RDK_FUZZ` sets how many random cases to try (default 100), `RDK_SEED` the first seed.
//! `RDK_FILLED=1` fuzzes with blocks that hold something, and compares what they hold at the end.
//! `RDK_NOVEL=1` fuzzes with what 26.4.1 brought or changed.
//! `RDK_EXPERIMENTS` lists the experiments to fuzz with, as in `redstone_experiments`.

use rdk_conform::bench::World;
use rdk_conform::chance::{Verdict, rule};
use rdk_conform::fuzz::{filled_case, novel_case, random_case, shrink};
use rdk_conform::record::Record;
use rdk_conform::spread::Runs;
use rdk_conform::{Case, compare, contents_differ, corpus_dir, game_data, load_corpus};
use rdk_core::data::GameData;
use rdk_real::{Server, home};
use std::sync::Arc;
use std::time::Duration;

mod bench_server;
use bench_server::{PROFILE, server, server_with};

#[test]
#[ignore]
fn record_missing_traces() {
    let mut missing = load_corpus(&corpus_dir()).expect("corpus");
    missing.retain(|(_, c)| c.trace.is_none() && c.profile == PROFILE);
    missing.sort_by(|a, b| a.1.experiments.cmp(&b.1.experiments));
    eprintln!("{} cases without a trace in {}", missing.len(), corpus_dir().display());
    let mut running: Option<(Vec<String>, Server)> = None;
    for (path, mut case) in missing {
        if running.as_ref().is_none_or(|(e, _)| *e != case.experiments) {
            if let Some((_, old)) = running.take() {
                old.stop();
            }
            running = Some((case.experiments.clone(), server_with(&case.experiments)));
        }
        let server = &mut running.as_mut().expect("server").1;
        let run = case.run_real(server).expect("run");
        // Updates draw directions with an experiment on, which a case must not hang on.
        if !case.experiments.is_empty()
            && let Some(m) = compare(&run.events, &case.run_real(server).expect("run").events)
        {
            eprintln!("{}: the game itself runs it two ways, so it is not recorded: {m}", path.display());
            continue;
        }
        for i in &run.issues {
            eprintln!("{}: {i}", path.display());
        }
        eprintln!("recorded {} changes for {}", run.events.len(), path.display());
        case.start = Some(run.start);
        case.trace = Some(run.events);
        case.contents = case.contents.map(|_| run.contents);
        case.save(&path).expect("save");
    }
    if let Some((_, server)) = running {
        server.stop();
    }
}

/// Checks the sensor traces and that both mobs stand on the sensor in the game.
#[test]
#[ignore]
fn sculk_sensor_step_on_matches_the_game() {
    use rdk_conform::ORIGIN;
    use rdk_core::{BlockState, Pos};
    use serde_json::json;

    let mut server = server();
    let data = game_data(PROFILE).expect("game data");
    let sensor = Pos::new(0, 1, 0);
    let at = sensor + ORIGIN;
    let fixtures: &[(&str, &[&str])] = &[("cow", &["inactive", "active"]), ("warden", &["inactive"])];
    for &(mob, phases) in fixtures {
        let mut case = Case::load(&corpus_dir().join(format!("sculk-step-{mob}.json"))).expect("case");
        let real = case.run_real(&mut server).expect("real run");
        case.start = Some(real.start);
        assert!(real.issues.is_empty(), "{mob}: {:?}", real.issues);

        let entities = server.call("entities", json!({ "area": [at, at] })).expect("entities");
        let [entity] = entities.as_array().expect("entity list").as_slice() else {
            panic!("{mob}: expected one entity on the sensor, got {entities}");
        };
        assert_eq!(entity["id"], format!("minecraft:{mob}"), "unexpected entity: {entity}");
        let uuid = entity["uuid"].as_str().expect("mob UUID");
        let probe = server.call("probe", json!({ "uuid": uuid })).expect("probe");
        assert_eq!(probe["on_ground"], true, "{mob} is not grounded: {probe}");
        assert_eq!(probe["block"], json!(at), "{mob} is outside the sensor block: {probe}");
        let y = entity["pos"][1].as_f64().expect("feet height");
        let top = f64::from(at.y) + 0.5;
        assert!((y - top).abs() < 1e-6, "{mob} stands at y={y}, expected the sensor's top at y={top}");

        let changes: Vec<_> = real.events.iter().filter(|e| Pos::new(e.2, e.3, e.4) == sensor).collect();
        assert_eq!(changes.len(), phases.len(), "{mob}: expected sensor phases {phases:?}, got {changes:?}");
        assert_eq!(changes[0].5, "air");
        for (change, phase) in changes.into_iter().zip(phases) {
            let state = BlockState::parse(&change.6).expect("sensor state");
            assert!(state.is("sculk_sensor"), "{mob}: {change}");
            assert_eq!(state.get("sculk_sensor_phase"), Some(*phase), "{mob}: {change}");
        }

        let sim = case.run_sim(data.clone()).expect("sim run");
        assert!(sim.issues.is_empty(), "{mob}: {:?}", sim.issues);
        if let Some(m) = compare(&real.events, &sim.events) {
            panic!("{mob}: {m}");
        }
    }
    server.stop();
}

/// Records the game's trace into the case, and when it started.
fn record(server: &mut Server, case: &mut Case) {
    let run = case.run_real(server).expect("real run");
    case.start = Some(run.start);
    case.trace = Some(run.events);
    case.contents = case.contents.take().map(|_| run.contents);
}

/// Runs the case on the simulator and twice on the game, or more where chance may be at work. One
/// the game runs two ways at once is not looked into further.
fn judge(server: &mut Server, case: &Case, data: &Arc<GameData>) -> Verdict {
    let a = case.run_real(server).expect("real run");
    judge_after(server, case, data, a)
}

/// Whether a smaller case still shows a disagreement. One run of the game that the simulator
/// copies is enough to say it does not, so only what may be kept is run again and judged in full.
fn still_disagrees(server: &mut Server, case: &Case, data: &Arc<GameData>) -> bool {
    let a = case.run_real(server).expect("real run");
    let sim = Case { start: Some(a.start), ..case.clone() }.run_sim(data.clone()).expect("sim run");
    let same = compare(&a.events, &sim.events).is_none() && contents_differ(&a.contents, &sim.contents).is_none();
    !same && judge_after(server, case, data, a) == Verdict::Disagree
}

/// [`judge`] with the game's first run done.
fn judge_after(server: &mut Server, case: &Case, data: &Arc<GameData>, a: rdk_conform::Run) -> Verdict {
    let b = case.run_real(server).expect("real run");
    if a.events != b.events || a.contents != b.contents {
        return Verdict::Random;
    }
    let case = Case { start: Some(a.start), ..case.clone() };
    let sim = case.run_sim(data.clone()).expect("sim run");
    let verdict = rule(&case, data, [&a, &b], &sim, &mut || case.run_real(server).map(Some)).expect("ruling").verdict;
    if verdict != Verdict::Agree || contents_differ(&a.contents, &sim.contents).is_none() {
        return verdict;
    }
    // The blocks agree and what they hold does not. Two runs of the game can draw alike, so if the
    // simulator can draw as they did, that is no proof of a fault.
    let drawn = |seed| case.run_sim_drawing(data.clone(), Some(seed)).expect("sim run");
    let same = |r: rdk_conform::Run| compare(&a.events, &r.events).is_none() && contents_differ(&a.contents, &r.contents).is_none();
    if (1..=20).any(|seed| same(drawn(seed))) {
        Verdict::Unsettled
    } else if sim.gaps.is_empty() {
        Verdict::Disagree
    } else {
        Verdict::NotCopied
    }
}

#[test]
#[ignore]
fn fuzz_against_the_game() {
    let n: u64 = std::env::var("RDK_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    let first: u64 = std::env::var("RDK_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let experiments: Vec<String> = std::env::var("RDK_EXPERIMENTS")
        .map(|v| v.split(',').filter(|e| !e.is_empty()).map(String::from).collect())
        .unwrap_or_default();
    let filled = std::env::var("RDK_FILLED").is_ok_and(|v| v != "0");
    let novel = std::env::var("RDK_NOVEL").is_ok_and(|v| v != "0");
    let make = if novel { novel_case } else if filled { filled_case } else { random_case };
    let mut server = server_with(&experiments);
    let data = game_data(PROFILE).expect("game data");
    let began = std::time::Instant::now();
    let (mut found, mut random, mut not_copied) = (Vec::new(), 0, Vec::new());
    for seed in first..first + n {
        let case = Case { experiments: experiments.clone(), ..make(seed, PROFILE) };
        match judge(&mut server, &case, &data) {
            Verdict::Agree => continue,
            v @ (Verdict::Random | Verdict::Unsettled) => {
                eprintln!("seed {seed} is left to chance: {v:?}");
                random += 1;
                continue;
            }
            Verdict::NotCopied => {
                let sim = case.run_sim(data.clone()).expect("sim run");
                eprintln!("seed {seed} NOT COPIED: {}", sim.notes.join("; "));
                not_copied.push(seed);
                continue;
            }
            Verdict::Disagree => {}
        }
        let mut small = shrink(&case, |c| still_disagrees(&mut server, c, &data));
        record(&mut server, &mut small);
        let kind = match (experiments.is_empty(), filled) {
            _ if novel => "novel-fuzz",
            (true, false) => "fuzz",
            (false, false) => "experiment-fuzz",
            (true, true) => "filled-fuzz",
            (false, true) => "experiment-filled-fuzz",
        };
        let path = corpus_dir().join(format!("{kind}-{seed}.json"));
        small.save(&path).expect("save");
        let sim = small.run_sim(data.clone()).unwrap();
        let held = small.contents.as_ref().and_then(|c| contents_differ(c, &sim.contents));
        match compare(small.trace.as_ref().unwrap(), &sim.events).map(|m| m.to_string()).or(held) {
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
        "{} of {n} random cases disagree, {random} run differently each time on the game, {} differ where the \
         simulator says it does not copy something ({not_copied:?}), in {:.0} s: {found:?}",
        found.len(),
        not_copied.len(),
        began.elapsed().as_secs_f64()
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

/// Pastes each downloaded machine (`.rdk/downloads`, or the folder `RDK_MACHINES`), lets it run, uses its levers and buttons, and
/// compares the game with the simulator. `RDK_ONLY` keeps files whose path contains it; `RDK_SHRINK`
/// shrinks disagreements into corpus cases. `RDK_RECORDS` is a folder, best given in full, to keep the
/// runs of the game in wherever the sides do not simply agree; `judge_recorded_machines` judges them
/// again with no server.
///
/// `RANDOM` is chance alone, `UNSETTLED` chance that may hide a difference, to be read by a person;
/// see [`rdk_conform::chance`]. An `UNSETTLED` machine runs `RDK_RUNS` times more in the game (40, or
/// as often as it can in 10 minutes; 0 leaves it), to compare how chance spreads what it does: see [`rdk_conform::spread`].
#[test]
#[ignore]
fn compare_real_machines() {
    use rdk_conform::bench::{read_states, upgrade};
    use rdk_conform::circuits::{case_from_volume, crop, shrink_blocks};
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let shrinking = std::env::var("RDK_SHRINK").is_ok();
    let records = std::env::var_os("RDK_RECORDS").map(std::path::PathBuf::from);
    let spread_runs = std::env::var("RDK_RUNS").map_or(40, |v| v.parse().expect("RDK_RUNS, a number"));
    let root = std::env::var_os("RDK_MACHINES").map(std::path::PathBuf::from);
    let root = root.unwrap_or_else(|| home().join(".rdk").join("downloads"));
    let wanted = |p: &std::path::PathBuf| only.split(',').any(|o| p.to_string_lossy().contains(o));
    let files: Vec<_> = schematics(&root).into_iter().filter(wanted).collect();
    let mut server = server();
    let data = game_data(PROFILE).expect("game data");
    let mut tally = std::collections::BTreeMap::<String, usize>::new();
    'files: for path in &files {
        let short = path.strip_prefix(&root).unwrap_or(path).display().to_string();
        let mut s = match rdk_schematic::read(path).and_then(|s| upgrade(&mut server, &s)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("UNREADABLE {short}: {e:#}");
                *tally.entry("unreadable".into()).or_default() += 1;
                continue;
            }
        };
        if s.volume.area.size().y > 200 {
            eprintln!("TOO TALL   {short}");
            *tally.entry("too tall".into()).or_default() += 1;
            continue;
        }
        for said in read_states(&data, &mut s.volume) {
            eprintln!("READ AS    {short}: {said}");
        }
        let mut case = case_from_volume(&s.volume, &short, PROFILE).expect("case");
        let blocks = case.setup.len();
        let inputs = case.steps.iter().filter(|s| matches!(s, rdk_conform::Step::Use { .. })).count();
        // A machine that parts at a random tick runs again without them, and is tallied apart: what
        // its random ticks do stays unchecked.
        let mut still = "";
        let (sim, m) = loop {
            // A schematic may hold blocks of mods the server does not run.
            let runs = case.run_real(&mut server).and_then(|a| Ok((a, case.run_real(&mut server)?)));
            let (a, b) = match runs {
                Ok(r) => r,
                Err(e) if server.alive() => {
                    eprintln!("REFUSED    {short}: {e:#}");
                    *tally.entry("refused".into()).or_default() += 1;
                    continue 'files;
                }
                Err(e) => panic!("real run of {short}: {e:#}"),
            };
            case.start = Some(a.start);
            let sim = match case.run_sim(data.clone()) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("SIM ERROR  {short}: {e:#}");
                    *tally.entry("sim error".into()).or_default() += 1;
                    continue 'files;
                }
            };
            let game = compare(&a.events, &b.events);
            let found = compare(&a.events, &sim.events);
            if still.is_empty() && [&game, &found].into_iter().flatten().any(|m| m.at_random_tick()) {
                eprintln!("RANDOM TICK {short}: {}", game.or(found).unwrap());
                case = case.without_random_ticks();
                still = " without random ticks";
                continue;
            }
            let mut runs = vec![a.events.clone(), b.events.clone()];
            let mut again = || {
                let c = case.run_real(&mut server)?;
                runs.push(c.events.clone());
                Ok(Some(c))
            };
            let ruling = rule(&case, &data, [&a, &b], &sim, &mut again)
                .unwrap_or_else(|e| panic!("judging {short}: {e:#}"));
            if still.is_empty() && ruling.at_random_tick {
                eprintln!("RANDOM TICK {short}: {}", ruling.said);
                case = case.without_random_ticks();
                still = " without random ticks";
                continue;
            }
            let mut kinds: Vec<String> =
                sim.notes.iter().map(|n| n.split(": ").nth(1).unwrap_or(n).to_string()).collect();
            kinds.sort();
            kinds.dedup();
            let notes = if kinds.is_empty() { String::new() } else { format!(" notes: {}", kinds.join("; ")) };
            let (name, kind) = match ruling.verdict {
                Verdict::Agree => ("AGREE     ", "agree"),
                Verdict::Random => ("RANDOM    ", "random"),
                Verdict::Unsettled => ("UNSETTLED ", "unsettled"),
                Verdict::NotCopied => ("NOT COPIED", "not copied"),
                Verdict::Disagree => ("DISAGREE  ", "disagree"),
            };
            eprintln!("{name} {short} ({blocks} blocks, {inputs} inputs, {} changes){still}{notes}", a.events.len());
            eprint!("{}", ruling.said);
            if let Some(folder) = &records
                && ruling.verdict != Verdict::Agree
            {
                let record = Record { case: case.clone(), runs };
                eprintln!("  recorded in {}", record.write(folder).expect("a record").display());
            }
            *tally.entry(format!("{kind}{still}")).or_default() += 1;
            // What no one run can settle, many do together.
            if ruling.verdict == Verdict::Unsettled && spread_runs > 0 {
                let game = Runs::of_game(&case, &mut server, spread_runs, Duration::from_secs(600))
                    .unwrap_or_else(|e| panic!("running {short} again: {e:#}"));
                if let Some(folder) = &records {
                    eprintln!("  recorded in {}", game.write(folder).expect("a record").display());
                }
                let spread = game.judge(&data, 10 * spread_runs).expect("a comparison");
                eprintln!("  {spread}");
                let kind = if spread.same() { "same spread" } else { "other spread" };
                *tally.entry(format!("unsettled: {kind}{still}")).or_default() += 1;
            }
            match found.or(game) {
                Some(m) if ruling.verdict == Verdict::Disagree => break (sim, m),
                _ => continue 'files,
            }
        };
        let first = m.game.as_ref().or(m.sim.as_ref()).unwrap();
        if let Some(why) = sim.why.get(m.index).filter(|w| !w.is_empty()) {
            eprint!("  why the simulator did it:\n{}", why.lines().map(|l| format!("    {l}\n")).collect::<String>());
        }
        if !shrinking {
            continue;
        }
        let center = rdk_core::Pos::new(first.2, first.3, first.4);
        let mut fails = |c: &Case| still_disagrees(&mut server, c, &data);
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
        record(&mut server, &mut small);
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

/// Drops items onto a few kinds of ground on both sides and checks that they sit in the same
/// place after every tick.
#[test]
#[ignore]
fn items_move_as_in_the_game() {
    use rdk_conform::ORIGIN;
    use rdk_core::BlockState;
    use serde_json::json;
    let data = game_data(PROFILE).expect("game data");
    let mut server = server();
    type Block<'a> = (i32, i32, i32, &'a str);
    // A name, the blocks, the item's starting speed, and a block set with updates at tick 15.
    type Floor<'a> = (&'a str, &'a [Block<'a>], [f64; 3], Option<Block<'a>>);
    let floors: &[Floor] = &[
        ("stone", &[(0, 0, 0, "stone"), (1, 0, 0, "stone"), (2, 0, 0, "stone")], [0.12, 0.25, 0.03], None),
        ("ice", &[(0, 0, 0, "ice"), (1, 0, 0, "ice"), (2, 0, 0, "ice"), (3, 0, 0, "ice")], [0.2, 0.1, 0.0], None),
        ("slime", &[(0, 0, 0, "slime_block")], [0.0, 0.0, 0.0], None),
        ("soul sand", &[(0, 0, 0, "soul_sand"), (1, 0, 0, "soul_sand")], [0.15, 0.0, 0.0], None),
        (
            "flowing water",
            &[
                (0, 0, 0, "stone"),
                (1, 0, 0, "stone"),
                (2, 0, 0, "stone"),
                (0, 1, 0, "water[level=1]"),
                (1, 1, 0, "water[level=2]"),
                (2, 1, 0, "water[level=3]"),
            ],
            [0.0, 0.0, 0.0],
            None,
        ),
        ("hopper", &[(0, 0, 0, "hopper[facing=down,enabled=true]")], [0.0, 0.0, 0.0], None),
        ("wooden plate", &[(0, 0, 0, "stone"), (0, 1, 0, "oak_pressure_plate[powered=false]")], [0.0, 0.0, 0.0], None),
        ("weighted plate", &[(0, 0, 0, "stone"), (0, 1, 0, "light_weighted_pressure_plate[power=0]")], [0.0, 0.0, 0.0], None),
        (
            "bubbles up",
            &[
                (0, 0, 0, "soul_sand"),
                (0, 1, 0, "bubble_column[drag=false]"),
                (0, 2, 0, "bubble_column[drag=false]"),
                (0, 3, 0, "bubble_column[drag=false]"),
                (0, 4, 0, "bubble_column[drag=false]"),
            ],
            [0.0, 0.0, 0.0],
            None,
        ),
        (
            "bubbles down",
            &[
                (0, 0, 0, "magma_block"),
                (0, 1, 0, "bubble_column[drag=true]"),
                (0, 2, 0, "bubble_column[drag=true]"),
                (0, 3, 0, "bubble_column[drag=true]"),
                (0, 4, 0, "bubble_column[drag=true]"),
            ],
            [0.0, 0.3, 0.0],
            None,
        ),
        ("cobweb", &[(0, 0, 0, "stone"), (0, 1, 0, "cobweb"), (1, 0, 0, "stone")], [0.1, 0.0, 0.0], None),
        ("slime bounce", &[(0, 0, 0, "slime_block"), (1, 0, 0, "slime_block")], [0.12, 0.0, 0.0], None),
        ("fire", &[(0, 0, 0, "netherrack"), (0, 1, 0, "fire[age=0]")], [0.0, 0.0, 0.0], None),
        ("lava", &[(0, 0, 0, "stone"), (0, 1, 0, "lava"), (1, 1, 0, "stone")], [0.0, 0.0, 0.0], None),
        ("netherite in lava", &[(0, 0, 0, "stone"), (0, 1, 0, "lava")], [0.0, 0.0, 0.0], None),
        ("cactus", &[(0, 0, 0, "sand"), (0, 1, 0, "cactus[age=0]")], [0.0, 0.0, 0.0], None),
        (
            "honey slide",
            &[(0, 0, 0, "stone"), (1, 0, 0, "stone"), (1, 1, 0, "honey_block"), (1, 2, 0, "honey_block")],
            [0.0, 0.0, 0.0],
            None,
        ),
        (
            "piston push",
            &[(0, 0, 0, "stone"), (1, 0, 0, "stone"), (2, 0, 0, "stone"), (-1, 1, 0, "piston[facing=east,extended=false]")],
            [0.0, 0.0, 0.0],
            Some((-2, 1, 0, "redstone_block")),
        ),
        (
            "slime launch",
            &[(0, 0, 0, "piston[facing=up,extended=false]"), (0, 1, 0, "slime_block")],
            [0.0, 0.0, 0.0],
            Some((-1, 0, 0, "redstone_block")),
        ),
        (
            "honey carry",
            &[
                (0, 0, 0, "stone"),
                (1, 0, 0, "stone"),
                (-1, 1, 0, "piston[facing=east,extended=false]"),
                (0, 1, 0, "honey_block"),
            ],
            [0.0, 0.0, 0.0],
            Some((-2, 1, 0, "redstone_block")),
        ),
        (
            "sticky pull",
            &[
                (-3, 1, 0, "redstone_block"),
                (-2, 1, 0, "sticky_piston[facing=east,extended=true]"),
                (-1, 1, 0, "piston_head[facing=east,short=false,type=sticky]"),
                (0, 1, 0, "stone"),
            ],
            [0.0, 0.0, 0.0],
            Some((-3, 1, 0, "air")),
        ),
    ];
    let mut bad = Vec::new();
    for (name, blocks, vel, action) in floors {
        let area = json!([[ORIGIN.x - 2, ORIGIN.y - 2, ORIGIN.z - 2], [ORIGIN.x + 6, ORIGIN.y + 6, ORIGIN.z + 2]]);
        server.call("clear", json!({ "area": area })).expect("clear");
        let set: Vec<_> =
            blocks.iter().map(|(x, y, z, s)| json!([x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z, s])).collect();
        server.call("set", json!({ "blocks": set, "update": false })).expect("set");
        // The honey case drops the item just beside the honey so it falls along its side.
        let x = if *name == "honey slide" { 0.93 } else { 0.5 };
        let start = [ORIGIN.x as f64 + x, ORIGIN.y as f64 + 3.0, ORIGIN.z as f64 + 0.5];
        let item = if name.starts_with("netherite") { "minecraft:netherite_scrap" } else { "minecraft:cobblestone" };
        let nbt = format!(
            "{{Item:{{id:\"{item}\",count:3}},Motion:[{:?}d,{:?}d,{:?}d],PickupDelay:32767s}}",
            vel[0], vel[1], vel[2]
        );
        let e = server.call("summon", json!({ "entity": "item", "pos": start, "snbt": nbt })).expect("summon");
        let eid = e["eid"].as_u64().expect("eid");
        let mut sim = rdk_sim::Sim::new(data.clone(), rdk_sim::Rules::detect(&data));
        for (x, y, z, s) in blocks.iter() {
            let id = data.id_of(&BlockState::parse(s).unwrap()).unwrap();
            sim.put(rdk_core::Pos::new(x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z), id);
        }
        sim.summon_item(start, *vel, item, 3, eid);
        for t in 1..=60 {
            if t == 15
                && let Some((x, y, z, b)) = action
            {
                let p = [x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z];
                server.call("set", json!({ "blocks": [[p[0], p[1], p[2], b]], "update": true })).expect("set");
                let id = data.id_of(&BlockState::parse(b).unwrap()).unwrap();
                sim.set(rdk_core::Pos::new(p[0], p[1], p[2]), id);
            }
            server.call("tick", json!({ "n": 1 })).expect("tick");
            sim.run(1);
            let real = server.call("entities", json!({ "area": area })).expect("entities");
            let real_raw = real.clone();
            let real: Vec<[f64; 3]> = real
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    let p = e["pos"].as_array().unwrap();
                    [p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap()]
                })
                .collect();
            // As the game picks entities: the item's box, 0.25 wide and tall, touches the area.
            let inside = |p: &[f64; 3]| {
                let lo = [ORIGIN.x - 2, ORIGIN.y - 2, ORIGIN.z - 2];
                let hi = [ORIGIN.x + 7, ORIGIN.y + 7, ORIGIN.z + 3];
                let (min, max) = ([p[0] - 0.125, p[1], p[2] - 0.125], [p[0] + 0.125, p[1] + 0.25, p[2] + 0.125]);
                (0..3).all(|k| max[k] > lo[k] as f64 && min[k] < hi[k] as f64)
            };
            let mine: Vec<[f64; 3]> =
                sim.entities().iter().filter(|e| e.alive && inside(&e.pos)).map(|e| e.pos).collect();
            if std::env::var("RDK_ITEM_TRACE").is_ok_and(|v| *name == v) {
                let v: Vec<_> = sim.entities().iter().map(|e| e.vel).collect();
                eprintln!("{t}: game {real_raw} | sim {mine:?} {v:?}");
                let col = json!([[ORIGIN.x, ORIGIN.y - 1, ORIGIN.z], [ORIGIN.x + 2, ORIGIN.y + 3, ORIGIN.z]]);
                let g = server.call("get", json!({ "area": col, "block_entities": false })).expect("get");
                eprintln!("   blocks {} {}", g["palette"], g["data"]);
                if let Some(u) = real_raw[0]["uuid"].as_str() {
                    eprintln!("   probe {}", server.call("probe", json!({ "uuid": u })).expect("probe"));
                }
            }
            for (x, y, z, _) in blocks.iter() {
                let p = [x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z];
                let got = server.call("get", json!({ "area": [p, p], "block_entities": false })).expect("get");
                let game = got["palette"][got["data"][0].as_u64().unwrap() as usize].as_str().unwrap_or("").to_string();
                let game = game.trim_start_matches("minecraft:").to_string();
                let here = data.name(sim.get(rdk_core::Pos::new(p[0], p[1], p[2]))).to_string();
                if game != here {
                    bad.push(format!("{name}: tick {t}: block {p:?} is {game} in the game, {here} in the simulator"));
                }
            }
            let same = real.len() == mine.len()
                && real.iter().zip(&mine).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6));
            if !same {
                bad.push(format!("{name}: tick {t}: game {real:?}, simulator {mine:?}"));
                break;
            }
        }
    }
    server.stop();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Runs scenarios on one game and then on the simulator, started alike, and prints how every row
/// compares before it fails for any.
fn match_the_game(names: &[&str]) {
    let all: Vec<_> = names.iter().map(|n| rdk_conform::scenarios::find(n)).collect();
    let experiments: Vec<String> = all[0].experiments().iter().map(|e| e.to_string()).collect();
    let mut server = server_with(&experiments);
    let mut world = World::game(&mut server, game_data(PROFILE).expect("game data"));
    let mut bad = Vec::new();
    let seed = std::env::var("RDK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    for scenario in all {
        assert_eq!(scenario.experiments(), experiments, "{} takes a server of its own", scenario.name);
        let started = std::time::Instant::now();
        let real = scenario.measure(&mut world);
        let (starts, ids) = (std::mem::take(&mut world.starts), std::mem::take(&mut world.ids));
        if ids.crossed.iter().any(|c| !c.is_empty()) {
            println!("the game's entity ids: summoned {:?}, crossed {:?}", ids.summoned, ids.crossed);
        }
        let took = started.elapsed().as_secs_f64();
        let mut sim_world = World::sim(scenario.data(game_data(PROFILE).expect("game data")), seed, starts);
        sim_world.ids = ids;
        let sim = scenario.measure(&mut sim_world);
        let lines = rdk_conform::report::compare(&real, &sim);
        for l in &lines {
            println!("{l}");
        }
        for n in world.take_notes().iter().chain(&sim_world.take_notes()) {
            println!("note     {n}");
        }
        let apart = lines.iter().filter(|l| !l.same).count();
        println!("{}: {apart} of {} rows disagree, the game took {took:.0} s", scenario.name, lines.len());
        if apart > 0 {
            bad.push(scenario.name);
        }
    }
    server.stop();
    assert!(bad.is_empty(), "rows disagree with the game: {bad:?}");
}

/// The scenarios that `RDK_ONLY` names, separated by commas, on one server.
#[test]
#[ignore]
fn chosen_scenarios() {
    let only = std::env::var("RDK_ONLY").expect("RDK_ONLY");
    match_the_game(&only.split(',').collect::<Vec<_>>());
}

macro_rules! scenarios {
    ($($name:ident),* $(,)?) => {
        $(#[test] #[ignore] fn $name() { match_the_game(&[stringify!($name)]); })*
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

/// Chunks that load and unload as the game has it, on a bench server whose chunks were set free
/// and on the simulator alike. `at` counts blocks from the case's first chunk, along x.
mod chunks {
    use super::PROFILE;
    use super::bench_server::server_of;
    use rdk_conform::game_data;
    use rdk_core::data::GameData;
    use rdk_core::nbt::Nbt;
    use rdk_core::{BlockState, Pos};
    use rdk_real::Server;
    use rdk_sim::ChunkSystem::{self, Moonrise, Vanilla};
    use rdk_sim::{ChunkRules, PlayerOptions, Rules, Sim};
    use serde_json::{Value, json};
    use std::sync::Arc;

    enum Act {
        /// Force-loads the chunk so many along x, or stops that.
        Force(i32, bool),
        /// Pastes a block, which tells no neighbour.
        Paste(i32, i32, &'static str),
        Set(i32, i32, &'static str),
        Cooldown(i32, i32, i32),
        /// An item that lies on a block.
        Item(i32, i32),
        /// A player this far along z.
        Player(i32),
        /// A pearl of that player thrown along x.
        Pearl,
        Tick(u32),
        /// Ticks nobody looks at.
        Pass(u32),
    }
    use Act::*;

    #[derive(Clone, Copy, PartialEq)]
    enum Inside {
        Nothing,
        /// The cooldown of the hopper there.
        Hopper(i32, i32),
        /// The age of the only item.
        Item,
    }

    struct Case {
        name: &'static str,
        acts: Vec<Act>,
        /// The blocks and the chunks to look at after every tick.
        blocks: &'static [(i32, i32)],
        chunks: i32,
        /// What to follow in the first chunk while its block entities run.
        inside: Inside,
        autosave_in: u32,
    }

    const REPEATER: &str = "repeater[facing=west,delay=4]";
    const OFF: &str = "lever[face=floor,facing=east]";
    const ON: &str = "lever[face=floor,facing=east,powered=true]";

    fn cases() -> Vec<Case> {
        // Repeaters in a chunk that runs, one that ticks blocks and one that is only loaded, and a
        // piston at the edge of the second that pushes into the third.
        let mut border = vec![Force(0, true), Tick(3)];
        for c in 0..3 {
            for x in 7..=8 {
                border.push(Paste(c * 16 + x, 0, "stone"));
            }
            border.extend([Paste(c * 16 + 8, 1, REPEATER), Paste(c * 16 + 7, 1, OFF)]);
        }
        border.extend([Paste(31, 1, "piston[facing=east]"), Paste(32, 1, "stone"), Paste(31, 2, OFF), Tick(3)]);
        border.extend([Set(7, 1, ON), Set(23, 1, ON), Set(39, 1, ON), Set(31, 2, ON), Tick(12)]);
        border.extend([Force(1, true), Tick(12), Force(1, false), Tick(12), Set(31, 2, OFF), Tick(12)]);
        // A repeater whose input is in the next chunk, both unloaded while it waits.
        let reload = |also: Option<Act>, away| {
            let mut acts = vec![Force(0, true), Force(1, true), Tick(3)];
            acts.extend((14..=17).map(|x| Paste(x, 0, "stone")));
            acts.extend([Paste(16, 1, REPEATER), Paste(15, 1, OFF), Tick(205), Set(15, 1, ON)]);
            acts.extend(also);
            acts.extend([Tick(3), Force(0, false), Force(1, false), Tick(away), Force(0, true), Force(1, true), Tick(20)]);
            acts
        };
        let hopper = |ticks| {
            let hopper = Paste(8, 1, "hopper[facing=down]");
            let mut acts = vec![Force(0, true), Tick(3), hopper, Cooldown(8, 1, 10_000), Tick(4)];
            acts.extend([Paste(8, 6, "stone"), Pass(ticks), Force(0, false), Tick(40), Force(0, true), Tick(3)]);
            acts
        };
        // A piston that throws off its lever, and whose chunk goes while it draws back.
        let mut moving = vec![Force(0, true), Tick(3), Paste(8, 0, "stone"), Paste(8, 1, "piston[facing=east]")];
        moving.extend([Paste(9, 1, "stone"), Paste(8, 2, OFF), Tick(3), Set(8, 2, ON), Tick(2), Force(0, false)]);
        moving.extend([Tick(40), Force(0, true), Tick(6)]);
        let mut item = vec![Force(0, true), Tick(3), Paste(8, 0, "stone"), Item(8, 1), Tick(5), Force(0, false)];
        item.extend([Tick(40), Force(0, true), Tick(5)]);
        let pearl = vec![Force(0, true), Player(640), Tick(5), Pearl, Tick(1), Force(0, false), Tick(60)];
        let case = |name, acts, blocks, chunks| Case { name, acts, blocks, chunks, inside: Inside::Nothing, autosave_in: 20_000 };
        let hopper_in = Inside::Hopper(8, 1);
        let row: &[(i32, i32)] = &[(8, 1), (24, 1), (40, 1), (31, 1), (32, 1), (33, 1)];
        vec![
            case("border", border, row, 4),
            case("reload_unmarked", reload(None, 5), &[(15, 1), (16, 1)], 3),
            case("reload_marked", reload(Some(Set(24, 1, "stone")), 5), &[(15, 1), (16, 1)], 3),
            case("reload_shaded", reload(Some(Set(15, 2, "stone")), 5), &[(15, 1), (16, 1)], 3),
            case("away_unmarked", reload(None, 40), &[(15, 1), (16, 1)], 3),
            case("away_marked", reload(Some(Set(24, 1, "stone")), 40), &[(15, 1), (16, 1)], 3),
            case("away_moving", moving, &[(8, 1), (9, 1), (10, 1)], 1),
            Case { inside: Inside::Item, ..case("away_item", item, &[], 1) },
            Case { inside: hopper_in, ..case("hopper_marked", hopper(100), &[], 1) },
            Case { inside: hopper_in, ..case("hopper_ten_seconds", hopper(210), &[], 1) },
            Case { inside: hopper_in, autosave_in: 12, ..case("hopper_autosave", hopper(100), &[], 1) },
            Case { inside: hopper_in, ..case("hopper_five_minutes", hopper(6100), &[], 1) },
            case("pearl", pearl, &[], 12),
        ]
    }

    /// The first chunk of case `k`, far from what other cases loaded.
    fn base(k: usize) -> i32 {
        100 * (k as i32 + 1)
    }

    fn place(k: usize, (x, y): (i32, i32)) -> Pos {
        Pos::new(base(k) * 16 + x, 60 + y, 8)
    }

    fn pearl(k: usize, owner: [i32; 4]) -> String {
        let p = place(k, (8, 60));
        let [a, b, c, d] = owner;
        format!("summon ender_pearl {} {} {} {{Motion:[1.5d,1d,0d],Owner:[I;{a},{b},{c},{d}]}}", p.x, p.y, p.z)
    }

    fn force(k: usize, chunk: i32, on: bool) -> String {
        let p = place(k, (chunk * 16, 0));
        format!("forceload {} {} {}", if on { "add" } else { "remove" }, p.x, p.z)
    }

    fn row(tick: u32, blocks: &[String], inside: Option<String>, scheduled: usize, levels: &[i64]) -> String {
        let inside = inside.map_or(String::new(), |c| format!(" inside {c}"));
        format!("tick {tick}: {} | {scheduled} scheduled{inside} | levels {levels:?}", blocks.join(", "))
    }

    fn name(data: &GameData, state: &str) -> String {
        let state = BlockState::parse(state).expect("state");
        data.id_of(&state).map_or(state.to_string(), |id| data.to_state(id).to_string())
    }

    fn on_the_simulator(k: usize, case: &Case, data: &Arc<GameData>, system: ChunkSystem) -> Vec<String> {
        let mut rules = Rules::detect(data);
        rules.random_tick_speed = 0;
        let (view_distance, simulation_distance, autosave_in) = (3, 3, case.autosave_in);
        let system = Some(system);
        rules.chunks = Some(ChunkRules { view_distance, simulation_distance, autosave_in, system, ..Default::default() });
        let mut s = Sim::new(data.clone(), rules);
        let id = |b: &str| data.id_of(&BlockState::parse(b).expect("state")).expect("a state");
        let (mut rows, mut now, mut owner) = (Vec::new(), 0, [0; 4]);
        let run = |s: &mut Sim, c: &str| {
            let errors = s.run_command(place(k, (8, 1)), c);
            assert!(errors.is_empty(), "{c}: {errors:?}");
        };
        for act in &case.acts {
            match *act {
                Force(c, on) => run(&mut s, &force(k, c, on)),
                Paste(x, y, b) => s.put(place(k, (x, y)), id(b)),
                Set(x, y, b) => _ = s.set(place(k, (x, y)), id(b)),
                Cooldown(x, y, n) => run(&mut s, &cooldown(place(k, (x, y)), n)),
                Item(x, y) => run(&mut s, &item(place(k, (x, y)))),
                Pass(n) => {
                    s.run(n as u64);
                    now += n;
                }
                Player(z) => {
                    let p = place(k, (8, 0)) + Pos::new(0, 0, z);
                    s.put(p, id("stone"));
                    let options = PlayerOptions::default();
                    let player = s.add_player([p.x as f64 + 0.5, p.y as f64 + 1.0, p.z as f64 + 0.5], &options);
                    let Some(Nbt::Compound(m)) = s.entity_data(player) else { panic!("the player is there") };
                    let Some(Nbt::IntArray(u)) = m.get("UUID") else { panic!("no UUID") };
                    owner = std::array::from_fn(|i| u[i]);
                }
                Pearl => run(&mut s, &pearl(k, owner)),
                Tick(n) => {
                    for _ in 0..n {
                        s.run(1);
                        now += 1;
                        let loaded = |p: Pos| s.chunk_levels(p.x >> 4, p.z >> 4).0 <= 33;
                        let blocks: Vec<String> = case
                            .blocks
                            .iter()
                            .map(|&b| place(k, b))
                            .map(|p| if loaded(p) { data.to_state(s.peek(p)).to_string() } else { "void_air".into() })
                            .collect();
                        let levels: Vec<i64> = (0..case.chunks).map(|c| s.chunk_levels(base(k) + c, 0).0 as i64).collect();
                        // Looking at a block entity keeps its chunk loaded, so not once it is let go.
                        let inside = (levels[0] <= 31).then(|| match case.inside {
                            Inside::Nothing => None,
                            Inside::Hopper(x, y) => Some((s.block_entity_data(place(k, (x, y))), "TransferCooldown")),
                            Inside::Item => Some((s.entities().first().and_then(|e| s.entity_data(e.uid)), "Age")),
                        });
                        let inside = inside.flatten().map(|(data, key)| match data {
                            Some(Nbt::Compound(m)) => match m.get(key) {
                                Some(Nbt::Int(n)) => n.to_string(),
                                Some(Nbt::Short(n)) => n.to_string(),
                                _ => "none".into(),
                            },
                            _ => "none".into(),
                        });
                        rows.push(row(now, &blocks, inside, s.scheduled().len(), &levels));
                    }
                }
            }
        }
        rows
    }

    fn cooldown(p: Pos, ticks: i32) -> String {
        format!("data merge block {} {} {} {{TransferCooldown:{ticks}}}", p.x, p.y, p.z)
    }

    fn item(p: Pos) -> String {
        let stone = "Motion:[0d,0d,0d],Item:{id:\"minecraft:stone\",count:1}";
        format!("summon item {}.5 {} {}.5 {{{stone}}}", p.x, p.y, p.z)
    }

    /// Tells also whose code loads the chunks there.
    fn on_the_game(k: usize, case: &Case, server: &mut Server, data: &GameData) -> (Vec<String>, ChunkSystem) {
        let mut call = |op: &str, args: Value| server.call(op, args).unwrap_or_else(|e| panic!("{op}: {e}"));
        // What other cases loaded takes its turn in the unloading and saving of Moonrise.
        call("free_chunks", json!({ "autosave_in": 6000 }));
        call("tick", json!({ "n": 60 }));
        let said = call("free_chunks", json!({ "autosave_in": case.autosave_in }));
        let system = if said["moonrise"].as_bool().expect("an answer") { Moonrise } else { Vanilla };
        let (mut rows, mut now, mut owner) = (Vec::new(), 0, [0; 4]);
        for act in &case.acts {
            match *act {
                Force(c, on) => _ = call("command", json!({ "cmd": force(k, c, on) })),
                Paste(x, y, b) => _ = call("set", json!({ "blocks": [block(place(k, (x, y)), b)], "update": false })),
                Set(x, y, b) => _ = call("set", json!({ "blocks": [block(place(k, (x, y)), b)] })),
                Cooldown(x, y, n) => _ = call("command", json!({ "cmd": cooldown(place(k, (x, y)), n) })),
                Item(x, y) => _ = call("command", json!({ "cmd": item(place(k, (x, y))) })),
                Pass(n) => {
                    for at in (0..n).step_by(500) {
                        call("tick", json!({ "n": (n - at).min(500) }));
                    }
                    now += n;
                }
                Player(z) => {
                    let p = place(k, (8, 0)) + Pos::new(0, 0, z);
                    call("set", json!({ "blocks": [block(p, "stone")], "update": false }));
                    let at = [p.x as f64 + 0.5, p.y as f64 + 1.0, p.z as f64 + 0.5];
                    let uuid = call("player", json!({ "pos": at }))["uuid"].as_str().expect("a UUID").replace('-', "");
                    owner = std::array::from_fn(|i| u32::from_str_radix(&uuid[i * 8..i * 8 + 8], 16).expect("hex") as i32);
                }
                Pearl => _ = call("command", json!({ "cmd": pearl(k, owner) })),
                Tick(n) => {
                    for _ in 0..n {
                        call("tick", json!({ "n": 1 }));
                        now += 1;
                        let mut blocks = Vec::new();
                        for &b in case.blocks {
                            let p = place(k, b);
                            let got = call("get", json!({ "area": [p, p], "block_entities": false }));
                            blocks.push(name(data, got["palette"][0].as_str().expect("a state")));
                        }
                        let mut levels = Vec::new();
                        for c in 0..case.chunks {
                            let level = call("chunk", json!({ "at": [base(k) + c, 0] }));
                            levels.push(level["level"].as_i64().expect("a level"));
                        }
                        let ask = match case.inside {
                            Inside::Hopper(x, y) => {
                                let p = place(k, (x, y));
                                Some(format!("data get block {} {} {} TransferCooldown", p.x, p.y, p.z))
                            }
                            Inside::Item => Some("data get entity @e[type=item,limit=1] Age".into()),
                            Inside::Nothing => None,
                        };
                        let inside = ask.filter(|_| levels[0] <= 31).map(|cmd| {
                            let said = call("command", json!({ "cmd": cmd }));
                            match said[0].as_str().expect("an answer") {
                                "The target block is not a block entity" | "No entity was found" => "none".into(),
                                line => line.rsplit(' ').next().unwrap_or_default().trim_end_matches('s').to_string(),
                            }
                        });
                        let (from, to) = (place(k, (0, 0)), place(k, (case.chunks * 16, 70)));
                        let waiting = call("scheduled", json!({ "area": [from, to] }));
                        rows.push(row(now, &blocks, inside, waiting.as_array().map_or(0, Vec::len), &levels));
                    }
                }
            }
        }
        call("player", json!({}));
        call("command", json!({ "cmd": "kill @e[type=item]" }));
        call("command", json!({ "cmd": "forceload remove all" }));
        (rows, system)
    }

    fn block(p: Pos, state: &str) -> Value {
        json!([p.x, p.y, p.z, state])
    }

    /// The simulator's half, with what each case is there to show.  Block entities wait a tick
    /// more than their chunk, until its entities are there.
    #[test]
    fn chunk_cases_show_what_they_are_for() {
        let data = game_data(PROFILE).expect("game data");
        for (k, case) in cases().iter().enumerate() {
            let [vanilla, moonrise] = [Vanilla, Moonrise].map(|system| on_the_simulator(k, case, &data, system));
            let last = |rows: &[String], text: &str| {
                let row = rows.last().expect("rows");
                assert!(row.contains(text), "{}: {text}\n{}", case.name, rows.join("\n"));
            };
            let both = |text: &str| [&vanilla, &moonrise].map(|rows| last(rows, text));
            let (on, off) = ("facing=west,locked=false,powered=true", "facing=west,locked=false,powered=false");
            // In how many ticks a tick still waits where no chunk is loaded.
            let waits = |rows: &[String]| rows.iter().filter(|r| r.contains("[45, 45, 45]") && r.contains("1 sch")).count();
            match case.name {
                "border" => {
                    // A moving block stays halfway in the chunk whose block entities do not tick.
                    assert!(vanilla[17].contains("moving_piston"), "{}", vanilla.join("\n"));
                    assert_eq!(vanilla, moonrise);
                    both("levels [31, 32, 33, 34]");
                }
                // Only Moonrise saves a chunk for the ticks scheduled in it.
                "reload_unmarked" => _ = (last(&vanilla, off), last(&moonrise, on)),
                "away_unmarked" => {
                    _ = (last(&vanilla, off), last(&moonrise, on));
                    assert!(waits(&vanilla) == 0 && waits(&moonrise) > 10, "{}", moonrise.join("\n"));
                }
                "reload_marked" | "reload_shaded" | "away_marked" => _ = both(on),
                "away_moving" => _ = both("piston[extended=false,facing=east], air, stone"),
                "away_item" => _ = (last(&vanilla, "inside 9 "), last(&moonrise, "inside 10 ")),
                "hopper_marked" => _ = (last(&vanilla, "inside 9894 "), last(&moonrise, "inside 9893 ")),
                "hopper_ten_seconds" => _ = (last(&vanilla, "inside 9801 "), last(&moonrise, "inside 9783 ")),
                "hopper_autosave" => _ = (last(&vanilla, "inside 9989 "), last(&moonrise, "inside 9988 ")),
                "hopper_five_minutes" => _ = (last(&vanilla, "inside 9801 "), last(&moonrise, "inside 4000 ")),
                _ => _ = both("levels [34, 33, 32, 31, 31, 32,"),
            }
        }
    }

    /// Real unloading and reloading: at the edge of what is loaded, of scheduled ticks and block
    /// entities whose chunk was or was not marked to be saved, and by a pearl.
    #[test]
    #[ignore]
    fn chunks_that_load_and_unload_match_the_game() {
        let profile = std::env::var("RDK_PROFILE").unwrap_or_else(|_| PROFILE.into());
        let mut server = server_of(&profile, &[]);
        let data = game_data(&profile).expect("game data");
        server.call("command", json!({ "cmd": "gamerule random_tick_speed 0" })).expect("game rule");
        let mut bad = Vec::new();
        for (k, case) in cases().iter().enumerate() {
            let (real, system) = on_the_game(k, case, &mut server, &data);
            let sim = on_the_simulator(k, case, &data, system);
            assert_eq!(real.len(), sim.len());
            let apart: Vec<_> = real.iter().zip(&sim).filter(|(r, s)| r != s).collect();
            println!("{} {system:?}: {} of {} ticks differ", case.name, apart.len(), real.len());
            for (r, s) in apart.iter().take(5) {
                println!("  game      {r}\n  simulator {s}");
            }
            if !apart.is_empty() {
                bad.push(case.name);
            }
        }
        server.stop();
        assert!(bad.is_empty(), "{bad:?} differ");
    }
}
