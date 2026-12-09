//! Saplings growing into trees at random ticks, by the configured features of the game data.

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

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

fn put(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let id = s.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    s.put(p(at), id);
}

fn name(s: &Sim, at: (i32, i32, i32)) -> String {
    s.data().name(s.get(p(at))).to_string()
}

/// A field of dirt 21 across at y 0, with the given saplings on it.
fn field(seed: u64, saplings: &[((i32, i32, i32), &str)]) -> Sim {
    let mut s = Sim::new(data(), Rules::detect(&data()));
    s.seed(seed);
    for x in -10..=10 {
        for z in -10..=10 {
            put(&mut s, (x, 0, z), "dirt");
        }
    }
    for &(at, text) in saplings {
        put(&mut s, at, text);
    }
    s
}

/// Runs until the block at `at` is no longer `was`, at most `limit` ticks.
fn run_until_changed(s: &mut Sim, at: (i32, i32, i32), was: &str, limit: u64) -> bool {
    for _ in 0..limit / 100 {
        s.run(100);
        if name(s, at) != was {
            return true;
        }
    }
    false
}

/// Every block of the box around the origin, by name.
fn blocks(s: &Sim) -> Vec<((i32, i32, i32), String)> {
    let mut out = Vec::new();
    for x in -10..=10 {
        for y in -3..=40 {
            for z in -10..=10 {
                let n = name(s, (x, y, z));
                if n != "air" {
                    out.push(((x, y, z), n));
                }
            }
        }
    }
    out
}

fn distance(n: &str) -> Option<u32> {
    let i = n.find("distance=")? + "distance=".len();
    n[i..i + 1].parse().ok()
}

#[test]
fn an_oak_sapling_grows_into_an_oak_whose_leaves_know_their_distance() {
    let oak = "oak_sapling[stage=1]";
    let mut s = field(11, &[((0, 1, 0), oak)]);
    assert!(run_until_changed(&mut s, (0, 1, 0), oak, 400_000), "the sapling grew");
    assert!(name(&s, (0, 1, 0)).starts_with("oak_log"));
    assert_eq!(name(&s, (0, 0, 0)), "dirt");
    let all = blocks(&s);
    let logs: Vec<(i32, i32, i32)> = all.iter().filter(|(_, n)| n.starts_with("oak_log")).map(|b| b.0).collect();
    let leaves: Vec<&((i32, i32, i32), String)> = all.iter().filter(|(_, n)| n.starts_with("oak_leaves")).collect();
    assert!(logs.len() >= 4, "a trunk: {logs:?}");
    assert!(leaves.len() > 20, "a crown");
    // Each leaf's distance is the fewest steps through leaves to a log, as `updateLeaves` sets it.
    for (at, n) in &leaves {
        let d = distance(n).unwrap();
        let near = logs.iter().map(|l| (l.0 - at.0).abs() + (l.1 - at.1).abs() + (l.2 - at.2).abs()).min().unwrap();
        assert!(d as i32 <= near.max(1) + 1 && d >= 1, "{at:?} {n} is {near} from a log");
        let touching = logs.iter().any(|l| (l.0 - at.0).abs() + (l.1 - at.1).abs() + (l.2 - at.2).abs() == 1);
        assert_eq!(d == 1, touching, "{at:?} {n}");
    }
    assert!(s.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("sapling grew")));
}

#[test]
fn the_same_seed_grows_the_same_tree() {
    let grow = |seed| {
        let birch = "birch_sapling[stage=1]";
        let mut s = field(seed, &[((0, 1, 0), birch)]);
        assert!(run_until_changed(&mut s, (0, 1, 0), birch, 400_000));
        blocks(&s)
    };
    assert_eq!(grow(5), grow(5));
    assert_ne!(grow(5), grow(6));
}

#[test]
fn four_spruce_saplings_grow_a_giant_spruce_on_podzol() {
    let sp = "spruce_sapling[stage=1]";
    let mut s = field(2, &[((0, 1, 0), sp), ((1, 1, 0), sp), ((0, 1, 1), sp), ((1, 1, 1), sp)]);
    assert!(run_until_changed(&mut s, (0, 1, 0), sp, 400_000));
    for at in [(0, 1, 0), (1, 1, 0), (0, 1, 1), (1, 1, 1)] {
        assert!(name(&s, at).starts_with("spruce_log"), "{at:?}: {}", name(&s, at));
    }
    // `AlterGroundDecorator` turns the dirt around the trunk to podzol.
    assert!(blocks(&s).iter().any(|(_, n)| n.starts_with("podzol")));
}

#[test]
fn a_lone_dark_oak_sapling_never_grows() {
    let dark = "dark_oak_sapling[stage=1]";
    let mut s = field(4, &[((0, 1, 0), dark)]);
    assert!(!run_until_changed(&mut s, (0, 1, 0), dark, 200_000));
}

#[test]
fn a_sapling_under_a_roof_stays_a_sapling() {
    let oak = "oak_sapling[stage=1]";
    let mut s = field(9, &[((0, 1, 0), oak)]);
    put(&mut s, (0, 3, 0), "glass");
    s.run(200_000);
    assert_eq!(name(&s, (0, 1, 0)), oak);
    assert!(s.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("sapling grows into")));
}

#[test]
fn four_dark_oak_saplings_grow_a_dark_oak() {
    let d = "dark_oak_sapling[stage=1]";
    let mut s = field(3, &[((0, 1, 0), d), ((1, 1, 0), d), ((0, 1, 1), d), ((1, 1, 1), d)]);
    assert!(run_until_changed(&mut s, (0, 1, 0), d, 400_000));
    let logs = blocks(&s).iter().filter(|(_, n)| n.starts_with("dark_oak_log")).count();
    assert!(logs >= 4 * 6, "a thick trunk: {logs} logs");
}

#[test]
fn a_mangrove_propagule_grows_a_mangrove_on_roots() {
    let m = "mangrove_propagule[age=4,hanging=false,stage=1,waterlogged=false]";
    let mut s = field(6, &[((0, 1, 0), m)]);
    assert!(run_until_changed(&mut s, (0, 1, 0), m, 400_000));
    let all = blocks(&s);
    assert!(all.iter().any(|(_, n)| n.starts_with("mangrove_roots")), "roots");
    assert!(all.iter().any(|(_, n)| n.starts_with("mangrove_log")), "a trunk");
}

#[test]
fn a_hanging_propagule_ripens() {
    let mut s = field(1, &[]);
    put(&mut s, (0, 5, 0), "mangrove_leaves[distance=1,persistent=true,waterlogged=false]");
    put(&mut s, (0, 4, 0), "mangrove_propagule[age=0,hanging=true,stage=0,waterlogged=false]");
    s.run(100_000);
    assert_eq!(name(&s, (0, 4, 0)), "mangrove_propagule[age=4,hanging=true,stage=0,waterlogged=false]");
}
