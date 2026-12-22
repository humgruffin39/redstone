//! Runs random cases with blocks that hold something on the simulator alone, and looks for what
//! needs no game to be wrong: a panic, a case that does not end, items from nowhere or gone.
//! `RDK_FUZZ` sets how many cases to try (default 300), `RDK_SEED` the first seed.

use rdk_conform::fuzz::{LEFTOVERS, filled_case, shrink};
use rdk_conform::{Case, Run, decode_nbt, game_data};
use rdk_core::data::GameData;
use rdk_core::nbt::Nbt;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROFILE: &str = "josanism";

/// How many items of each kind there are at the end, what a crafter makes counted as what it takes.
fn tally(run: &Run) -> BTreeMap<&'static str, u64> {
    let made: [(&str, &'static str, u64); 11] = [
        ("diamond", "diamond", 1),
        ("diamond_block", "diamond", 9),
        ("diamond_boots", "diamond", 4),
        ("diamond_helmet", "diamond", 5),
        ("diamond_leggings", "diamond", 7),
        ("diamond_chestplate", "diamond", 8),
        ("brick", "brick", 1),
        ("bricks", "brick", 4),
        ("flower_pot", "brick", 3),
        ("ender_pearl", "ender_pearl", 1),
        ("iron_sword", "iron_sword", 1),
    ];
    let mut out: BTreeMap<_, _> = made.iter().map(|m| (m.1, 0)).collect();
    let mut add = |id: &str, n: u64| {
        if let Some((_, of, by)) = made.iter().find(|m| m.0 == id) {
            *out.get_mut(of).unwrap() += n * by;
        }
    };
    for line in &run.contents {
        for word in line.split([' ', '[', ']', ',']) {
            if let Some((id, n)) = word.split_once('*') {
                let n: String = n.chars().take_while(char::is_ascii_digit).collect();
                add(id, n.parse().unwrap_or(0));
            }
        }
    }
    for (id, n) in &run.dropped {
        add(id.trim_start_matches("minecraft:"), u64::from(*n));
    }
    out
}

/// What is wrong with how a case runs, if anything.
fn wrong(case: &Case, data: &Arc<GameData>) -> Option<String> {
    let runs = catch_unwind(AssertUnwindSafe(|| {
        let before = Case { steps: Vec::new(), ..case.clone() }.run_sim(data.clone()).expect("run");
        (before, case.run_sim(data.clone()).expect("run"))
    }));
    let (before, after) = match runs {
        Ok(r) => r,
        Err(e) => {
            let text = e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string()));
            return Some(format!("panic: {}", text.unwrap_or_default()));
        }
    };
    // A sword melts and is mended. A shulker box or pot that breaks takes its items into its own.
    let has = |what: &str| case.setup.iter().any(|b| b.3.starts_with(what));
    let (was, is) = (tally(&before), tally(&after));
    for (id, n) in &was {
        let changes = match *id {
            "iron_sword" => ["furnace", "blast_furnace", "smoker", "crafter"].iter().any(|b| has(b)),
            // Pearls are made into other things, bricks into pots with sherds, and a diamond goes
            // into a star of gunpowder.
            "ender_pearl" | "brick" => has("crafter"),
            "diamond" => case.block_entities.iter().any(|b| to_text(&b.3).contains("gunpowder")),
            _ => false,
        };
        let packed = after.events.iter().any(|e| {
            (e.5.starts_with("shulker_box") || e.5.starts_with("decorated_pot"))
                && e.6.split('[').next() != e.5.split('[').next()
        });
        if is[id] != *n && !changes && !packed {
            return Some(format!("{n} {id} at first, {} at the end", is[id]));
        }
    }
    None
}

/// Items of the recipes that look at more than the kinds of their items.
const SPECIAL: [&str; 14] = [
    "sword", "bow", "leather", "wolf_armor", "shield", "banner", "written_book", "gunpowder", "firework_star", "brick",
    "sherd", "lingering_potion", "shulker_box", "wither_rose",
];

/// Kinds of things that happen in a case, to see that the cases reach them.
fn reached(case: &Case, run: &Run) -> Vec<&'static str> {
    let mut out = Vec::new();
    let turns = |block: &str, from: &str, to: &str| {
        let is = |s: &str, v: &str| s.split('[').next().is_some_and(|b| b.ends_with(block)) && s.contains(v);
        run.events.iter().filter(|e| is(&e.5, from) && is(&e.6, to)).count()
    };
    let opens = turns("hopper", "enabled=false", "enabled=true");
    let shuts = turns("hopper", "enabled=true", "enabled=false");
    let pushes = turns("piston", "extended=false", "extended=true");
    let pulls = run
        .events
        .iter()
        .filter(|e| e.5.contains("piston[") && e.5.contains("extended=true") && e.6.starts_with("moving_piston"))
        .count();
    let mut note = |yes: bool, what| {
        if yes {
            out.push(what)
        }
    };
    note(opens > 0, "a hopper opens");
    note(shuts > 0, "a hopper shuts");
    note(pushes + pulls >= 2, "pistons work twice or more");
    note(pulls >= 2, "pistons draw back twice or more");
    note(opens > 0 && shuts > 0 && pushes + pulls >= 2, "a hopper opens and shuts and pistons work twice or more");
    note(opens > 0 && pulls >= 2, "a hopper opens and pistons draw back twice or more");
    let in_events = run
        .events
        .iter()
        .any(|e| e.1.contains("event") && e.5.starts_with("hopper[enabled=false") && e.6.contains("enabled=true"));
    note(in_events, "a hopper opens in a block event");
    note(in_events && pulls >= 2, "a hopper opens in a block event and pistons draw back twice or more");
    note(case.name.contains(LEFTOVERS), "leftovers of old versions");
    let crafts = run.events.iter().filter(|e| e.5.contains("crafting=false") && e.6.contains("crafting=true"));
    note(crafts.clone().next().is_some(), "a crafter crafts");
    let special = |e: &rdk_conform::Event| {
        let held = case.block_entities.iter().find(|b| (b.0, b.1, b.2) == (e.2, e.3, e.4));
        held.is_some_and(|b| SPECIAL.iter().any(|id| to_text(&b.3).contains(id)))
    };
    note(crafts.clone().any(special), "a crafter crafts from items of a recipe that looks at more than kinds");
    note(!run.dropped.is_empty(), "items lie about");
    note(!run.issues.is_empty(), "a step does not go as written");
    note(!run.notes.is_empty(), "the simulator notes a gap");
    out
}

#[test]
fn filled_cases_run_and_keep_their_items() {
    let number = |k: &str, or: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (n, first) = (number("RDK_FUZZ", 300), number("RDK_SEED", 0));
    let data = game_data(PROFILE).expect("game data");
    let next = AtomicU64::new(first);
    let (failures, tallies, notes) =
        (Mutex::new(Vec::new()), Mutex::new(BTreeMap::<&str, u64>::new()), Mutex::new(BTreeMap::<String, u64>::new()));
    let busy: Vec<Mutex<Option<(u64, Instant)>>> =
        (0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(16)).map(|_| Mutex::new(None)).collect();
    let left = AtomicU64::new(busy.len() as u64);
    std::thread::scope(|s| {
        for slot in &busy {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= first + n {
                        break;
                    }
                    *slot.lock().unwrap() = Some((seed, Instant::now()));
                    let case = filled_case(seed, PROFILE);
                    if let Some(why) = wrong(&case, &data) {
                        failures.lock().unwrap().push((seed, why));
                        continue;
                    }
                    let run = case.run_sim(data.clone()).expect("run");
                    let again = case.run_sim_drawing(data.clone(), Some(seed + 1)).expect("run");
                    let mut t = tallies.lock().unwrap();
                    for r in reached(&case, &run) {
                        *t.entry(r).or_default() += 1;
                    }
                    if (&run.events, &run.contents) != (&again.events, &again.contents) {
                        *t.entry("hangs on chance").or_default() += 1;
                    }
                    let mut told: Vec<String> =
                        run.notes.iter().map(|n| n.split(": ").last().unwrap_or(n).to_string()).collect();
                    told.sort();
                    told.dedup();
                    for t in told {
                        *notes.lock().unwrap().entry(t).or_default() += 1;
                    }
                }
                *slot.lock().unwrap() = None;
                left.fetch_sub(1, Ordering::Relaxed);
            });
        }
        // A case that does not end cannot be stopped, so the whole test ends with its seed.
        while left.load(Ordering::Relaxed) > 0 {
            std::thread::sleep(Duration::from_millis(200));
            for slot in &busy {
                if let Some((seed, since)) = *slot.lock().unwrap()
                    && since.elapsed() > Duration::from_secs(120)
                {
                    eprintln!("seed {seed} does not end");
                    std::process::exit(101);
                }
            }
        }
    });
    println!("{n} cases from seed {first}: {:#?}\n{:#?}", tallies.into_inner().unwrap(), notes.into_inner().unwrap());
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    for (seed, why) in failures.iter().take(5) {
        // Another item count than the first may be another fault, but any helps.
        let kind = |w: &str| w.split(':').next().map(|k| k == "panic");
        let small = shrink(&filled_case(*seed, PROFILE), |c| wrong(c, &data).is_some_and(|w| kind(&w) == kind(why)));
        let tags: Vec<_> =
            small.block_entities.iter().map(|b| (b.0, b.1, b.2, plain(&decode_nbt(&b.3).unwrap()))).collect();
        println!(
            "seed {seed}: {why}\n  {:?}\n  {tags:?}\n  {:?}\n  {:?}",
            small.setup,
            small.steps,
            wrong(&small, &data)
        );
    }
    let list: Vec<String> = failures.iter().take(40).map(|(s, w)| format!("seed {s}: {w}")).collect();
    assert!(failures.is_empty(), "{} of {n} cases go wrong:\n{}", failures.len(), list.join("\n"));
}

fn plain(tag: &Nbt) -> String {
    rdk_core::nbt::to_snbt(tag)
}

fn to_text(data: &str) -> String {
    plain(&decode_nbt(data).unwrap())
}
