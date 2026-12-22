//! Runs cases on a real bench server: records the corpus's missing traces, and fuzzes the simulator
//! against the game. Slow and needs Java, so ignored by default:
//!
//! `cargo test -p rdk-conform --test live -- --ignored --nocapture --test-threads=1`
//!
//! A name after the `--` runs that test alone, as in `-- golem_trap --exact --ignored --nocapture`.
//!
//! `RDK_FUZZ` sets how many random cases to try (default 100), `RDK_SEED` the first seed.
//! `RDK_FILLED=1` fuzzes with blocks that hold something, and compares what they hold at the end.
//! `RDK_EXPERIMENTS` lists the experiments to fuzz with, as in `redstone_experiments`.

use rdk_conform::bench::World;
use rdk_conform::chance::{Verdict, rule};
use rdk_conform::fuzz::{filled_case, random_case, shrink};
use rdk_conform::{Case, compare, contents_differ, corpus_dir, game_data, load_corpus};
use rdk_core::data::GameData;
use rdk_real::{Server, home};
use std::sync::Arc;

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
    let b = case.run_real(server).expect("real run");
    if a.events != b.events || a.contents != b.contents {
        return Verdict::Random;
    }
    let case = Case { start: Some(a.start), ..case.clone() };
    let sim = case.run_sim(data.clone()).expect("sim run");
    let verdict = rule(&case, data, [&a, &b], &sim, &mut || case.run_real(server)).expect("ruling").verdict;
    if verdict != Verdict::Agree || contents_differ(&a.contents, &sim.contents).is_none() {
        return verdict;
    }
    // The blocks agree and what they hold does not. Two runs of the game can draw alike, so if the
    // simulator can draw as they did, that is no proof of a fault.
    let drawn = |seed| case.run_sim_drawing(data.clone(), Some(seed)).expect("sim run");
    let same = |r: rdk_conform::Run| compare(&a.events, &r.events).is_none() && contents_differ(&a.contents, &r.contents).is_none();
    if (1..=20).any(|seed| same(drawn(seed))) { Verdict::Unsettled } else { Verdict::Disagree }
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
    let make = if filled { filled_case } else { random_case };
    let mut server = server_with(&experiments);
    let data = game_data(PROFILE).expect("game data");
    let began = std::time::Instant::now();
    let (mut found, mut random) = (Vec::new(), 0);
    for seed in first..first + n {
        let case = Case { experiments: experiments.clone(), ..make(seed, PROFILE) };
        match judge(&mut server, &case, &data) {
            Verdict::Agree => continue,
            Verdict::Random | Verdict::Unsettled => {
                random += 1;
                continue;
            }
            Verdict::Disagree => {}
        }
        let mut small = shrink(&case, |c| judge(&mut server, c, &data) == Verdict::Disagree);
        record(&mut server, &mut small);
        let kind = match (experiments.is_empty(), filled) {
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
        "{} of {n} random cases disagree, {random} run differently each time on the game, in {:.0} s: {found:?}",
        found.len(),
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

/// Pastes each downloaded machine (`.rdk/downloads`), lets it run, uses its levers and buttons, and
/// compares the game with the simulator. `RDK_ONLY` keeps files whose path contains it; `RDK_SHRINK`
/// shrinks disagreements into corpus cases.
///
/// `RANDOM` is chance alone, `UNSETTLED` chance that may hide a difference, to be read by a person;
/// see [`rdk_conform::chance`].
#[test]
#[ignore]
fn compare_real_machines() {
    use rdk_conform::bench::upgrade;
    use rdk_conform::circuits::{case_from_volume, crop, shrink_blocks};
    let only = std::env::var("RDK_ONLY").unwrap_or_default();
    let shrinking = std::env::var("RDK_SHRINK").is_ok();
    let root = home().join(".rdk").join("downloads");
    let wanted = |p: &std::path::PathBuf| only.split(',').any(|o| p.to_string_lossy().contains(o));
    let files: Vec<_> = schematics(&root).into_iter().filter(wanted).collect();
    let mut server = server();
    let data = game_data(PROFILE).expect("game data");
    let mut tally = std::collections::BTreeMap::<String, usize>::new();
    'files: for path in &files {
        let short = path.strip_prefix(&root).unwrap_or(path).display().to_string();
        let s = match rdk_schematic::read(path).and_then(|s| upgrade(&mut server, &s)) {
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
            let ruling = rule(&case, &data, [&a, &b], &sim, &mut || case.run_real(&mut server))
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
                Verdict::Disagree => ("DISAGREE  ", "disagree"),
            };
            eprintln!("{name} {short} ({blocks} blocks, {inputs} inputs, {} changes){still}{notes}", a.events.len());
            eprint!("{}", ruling.said);
            *tally.entry(format!("{kind}{still}")).or_default() += 1;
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
        let mut fails = |c: &Case| judge(&mut server, c, &data) == Verdict::Disagree;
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

/// Runs a scenario on the game and then on the simulator, started alike, and prints how every row
/// compares before it fails for any.
fn matches_the_game(name: &str) {
    let scenario = rdk_conform::scenarios::find(name);
    let experiments: Vec<String> = scenario.experiments().iter().map(|e| e.to_string()).collect();
    let mut server = server_with(&experiments);
    let started = std::time::Instant::now();
    let mut world = World::game(&mut server, game_data(PROFILE).expect("game data"));
    let real = scenario.measure(&mut world);
    let (starts, ids, said) = (world.starts.clone(), std::mem::take(&mut world.ids), world.take_notes());
    let took = started.elapsed().as_secs_f64();
    server.stop();
    let seed = std::env::var("RDK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut world = World::sim(scenario.data(game_data(PROFILE).expect("game data")), seed, starts);
    world.ids = ids;
    let sim = scenario.measure(&mut world);
    let lines = rdk_conform::report::compare(&real, &sim);
    for l in &lines {
        println!("{l}");
    }
    for n in said.iter().chain(&world.take_notes()) {
        println!("note     {n}");
    }
    let bad = lines.iter().filter(|l| !l.same).count();
    println!("{name}: {bad} of {} rows disagree, the game took {took:.0} s", lines.len());
    assert_eq!(bad, 0, "{name}: rows disagree with the game");
}

macro_rules! scenarios {
    ($($name:ident),* $(,)?) => {
        $(#[test] #[ignore] fn $name() { matches_the_game(stringify!($name)); })*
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
    improved_minecarts,
);
