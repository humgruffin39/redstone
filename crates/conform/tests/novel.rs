//! Random cases of what 26.4.1 added, on the simulator alone. `RDK_FUZZ` and `RDK_SEED` work as in
//! the live tests.

use rdk_conform::fuzz::novel_case;
use rdk_conform::{Case, Run, decode_nbt, game_data};
use rdk_core::nbt::to_snbt;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const PROFILE: &str = rdk_core::standard::NAME;

/// What 400 cases have to reach.
const REACHED: [&str; 15] = [
    "a wire on honey",
    "a rail on honey",
    "a diode on honey",
    "a jukebox below a chest",
    "a jukebox takes a disc",
    "a list begins",
    "an icicle goes",
    "an icicle changes",
    "a crystal goes",
    "brittle ice cracks",
    "brittle ice breaks",
    "water becomes brittle ice",
    "water washes a wire away",
    "lava flows",
    "a sensor hears",
];

fn reached(case: &Case, run: &Run) -> Vec<&'static str> {
    let turns = |from: &str, to: &str| {
        run.events.iter().any(|e| (e.5.starts_with(from) || from.is_empty()) && e.6.starts_with(to))
    };
    let above = |p: (i32, i32, i32), what: &[&str]| {
        case.setup.iter().any(|b| (b.0, b.1, b.2) == (p.0, p.1 + 1, p.2) && what.iter().any(|w| b.3.starts_with(w)))
    };
    let on =
        |below: &str, what: &[&str]| case.setup.iter().any(|b| b.3.starts_with(below) && above((b.0, b.1, b.2), what));
    let held = |what: &str| case.block_entities.iter().any(|b| to_snbt(&decode_nbt(&b.3).unwrap()).contains(what));
    let mut out = Vec::new();
    let mut note = |yes: bool, what| {
        if yes {
            out.push(what)
        }
    };
    note(on("honey_block", &["redstone_wire"]), "a wire on honey");
    note(on("honey_block", &["rail", "powered_rail", "detector_rail"]), "a rail on honey");
    note(on("honey_block", &["repeater", "comparator"]), "a diode on honey");
    note(on("jukebox", &["chest", "trapped_chest", "waxed_copper_chest", "copper_chest"]), "a jukebox below a chest");
    note(turns("jukebox[has_record=false", "jukebox[has_record=true"), "a jukebox takes a disc");
    note(
        turns("jukebox[has_record=true,playlist_mode=false", "jukebox[has_record=true,playlist_mode=true"),
        "a list begins",
    );
    note(run.events.iter().any(|e| e.5.starts_with("icicle") && e.6 == "air"), "an icicle goes");
    note(run.events.iter().any(|e| e.5.starts_with("icicle") && e.6.starts_with("icicle")), "an icicle changes");
    note(
        run.events.iter().any(|e| e.5.starts_with("ice_crystal") && !e.6.starts_with("ice_crystal")),
        "a crystal goes",
    );
    note(turns("brittle_ice", "brittle_ice"), "brittle ice cracks");
    note(turns("brittle_ice", "air"), "brittle ice breaks");
    note(turns("", "brittle_ice[age=0]"), "water becomes brittle ice");
    note(turns("redstone_wire", "air") && turns("air", "water"), "water washes a wire away");
    note(turns("", "lava"), "lava flows");
    note(turns("sculk_sensor", "sculk_sensor"), "a sensor hears");
    for item in ["flint_and_steel", "ice_ball", "honeycomb", "shears", "tnt", "potion"] {
        note(turns("dispenser", "dispenser") && held(item), item);
    }
    note(!run.notes.is_empty(), "the simulator notes a gap");
    out
}

#[test]
fn novel_cases_run_and_reach_what_they_are_for() {
    let number = |k: &str, or: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (n, first) = (number("RDK_FUZZ", 400), number("RDK_SEED", 0));
    let data = game_data(PROFILE).expect("game data");
    let next = AtomicU64::new(first);
    let (failures, tallies) = (Mutex::new(Vec::new()), Mutex::new(BTreeMap::<String, u64>::new()));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= first + n {
                        break;
                    }
                    let case = novel_case(seed, PROFILE);
                    match catch_unwind(AssertUnwindSafe(|| case.run_sim(data.clone()).expect("run"))) {
                        Ok(run) => {
                            let mut t = tallies.lock().unwrap();
                            for r in reached(&case, &run) {
                                *t.entry(r.into()).or_default() += 1;
                            }
                            for n in &run.notes {
                                *t.entry(format!(
                                    "note: {} {}",
                                    n.split(" at ").next().unwrap_or(""),
                                    n.split(": ").last().unwrap_or(n)
                                ))
                                .or_default() += 1;
                            }
                        }
                        Err(_) => failures.lock().unwrap().push(seed),
                    }
                }
            });
        }
    });
    let tallies = tallies.into_inner().unwrap();
    println!("{n} cases from seed {first}: {tallies:#?}");
    assert!(failures.lock().unwrap().is_empty(), "these seeds panic: {:?}", failures.lock().unwrap());
    if n >= 400 {
        let missing: Vec<_> = REACHED.iter().filter(|r| !tallies.contains_key(**r)).collect();
        assert!(missing.is_empty(), "no case reaches {missing:?}");
    }
}
