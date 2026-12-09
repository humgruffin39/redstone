//! Random ticks: what grows and decays by chance, drawn the way the game draws.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{NoteKind, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

fn sim(seed: u64) -> Sim {
    let mut s = Sim::new(data(), Rules::detect(&data()));
    s.seed(seed);
    s
}

fn put(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let id = s.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    s.put(Pos::new(at.0, at.1, at.2), id);
}

fn name(s: &Sim, at: (i32, i32, i32)) -> String {
    s.data().name(s.get(Pos::new(at.0, at.1, at.2))).to_string()
}

fn cane(seed: u64) -> Sim {
    let mut s = sim(seed);
    for x in -1..=2 {
        for z in -1..=1 {
            put(&mut s, (x, -1, z), "stone");
        }
    }
    put(&mut s, (0, 0, 0), "sand");
    put(&mut s, (1, 0, 0), "water[level=0]");
    put(&mut s, (0, 1, 0), "sugar_cane[age=0]");
    s
}

#[test]
fn sugar_cane_grows_to_three_and_stops() {
    let mut s = cane(7);
    s.run(200_000);
    assert!(name(&s, (0, 2, 0)).starts_with("sugar_cane"));
    assert!(name(&s, (0, 3, 0)).starts_with("sugar_cane"));
    assert_eq!(name(&s, (0, 4, 0)), "air");
    assert!(s.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("sugar cane grew")));
}

#[test]
fn the_same_seed_gives_the_same_run_and_another_seed_another() {
    let grown_at = |seed| {
        let mut s = cane(seed);
        (1..).find(|_| {
            s.run(100);
            name(&s, (0, 2, 0)).starts_with("sugar_cane")
        })
    };
    let a = grown_at(1);
    assert_eq!(a, grown_at(1));
    assert_ne!(a, grown_at(2));
}

#[test]
fn leaves_without_a_log_decay_and_lit_redstone_ore_goes_dark() {
    let mut s = sim(3);
    put(&mut s, (0, 1, 0), "oak_leaves[distance=7,persistent=false,waterlogged=false]");
    put(&mut s, (2, 1, 0), "oak_leaves[distance=7,persistent=true,waterlogged=false]");
    put(&mut s, (4, 1, 0), "redstone_ore[lit=true]");
    s.run(20_000);
    assert_eq!(name(&s, (0, 1, 0)), "air");
    assert!(name(&s, (2, 1, 0)).starts_with("oak_leaves"), "persistent leaves stay");
    assert_eq!(name(&s, (4, 1, 0)), "redstone_ore[lit=false]");
}

#[test]
fn copper_weathers_one_stage_at_a_time() {
    let mut s = sim(5);
    put(&mut s, (0, 1, 0), "copper_block");
    let mut seen = vec![name(&s, (0, 1, 0))];
    for _ in 0..400 {
        s.run(2_000);
        let n = name(&s, (0, 1, 0));
        if seen.last() != Some(&n) {
            seen.push(n);
        }
    }
    assert_eq!(seen, ["copper_block", "exposed_copper", "weathered_copper", "oxidized_copper"]);
}
