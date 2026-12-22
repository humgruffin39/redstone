//! What a design costs, checked on small machines whose work follows from the game's code, and on
//! made-up times whose rates are known.

use rdk_bench::cost::{Bulk, Job, Load, Rates, Sample, compare, count, plan, rigs, time};
use rdk_bench::{Op, Setup, World, game_data};
use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Pos, Volume};
use rdk_real::timing::{Spread, Timing};
use rdk_sim::meter::{Row, Work};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

const PROFILE: &str = "josanism";

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| game_data(PROFILE).expect("game data")).clone()
}

fn set(x: i32, y: i32, z: i32, state: &str) -> Op {
    Op::Set { at: Pos::new(x, y, z), state: state.into(), strict: false }
}

fn job(start: Vec<Op>) -> Job {
    Job { start, settle: 16, ticks: 80, ..Job::new(Setup::new((0, 0, 0), (7, 3, 7))) }
}

fn load(job: &Job) -> Load {
    count(&mut World::sim(data(), 1, Vec::new()), job).unwrap()
}

/// `n` pairs of hoppers that point into each other and pass one stone to and fro.
fn hopper_clocks(n: i32) -> Job {
    let mut ops = Vec::new();
    for z in 0..n {
        ops.push(set(0, 1, 2 * z, "hopper[facing=east]"));
        ops.push(set(1, 1, 2 * z, "hopper[facing=west]"));
        ops.push(Op::Insert { at: Pos::new(0, 1, 2 * z), item: "stone".into(), count: Some(1), slot: None });
    }
    job(ops)
}

/// The air around a design is no part of its size, and a door is two blocks but one item.
#[test]
fn bulk_tells_size_blocks_and_items() {
    let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(9, 4, 9)));
    for (x, y, state) in [(1, 1, "oak_door[half=lower]"), (1, 2, "oak_door[half=upper]"), (4, 1, "stone")] {
        v.set(Pos::new(x, y, 1), BlockState::parse(state).unwrap());
    }
    let b = Bulk::of(&v, &data());
    assert_eq!((b.size, b.blocks), ([4, 2, 1], 3));
    let items: BTreeMap<_, _> = b.materials.blocks.iter().map(|n| (n.item.as_str(), n.count)).collect();
    assert_eq!(items.values().sum::<u64>(), 2, "{items:?}");
}

/// `HopperBlockEntity.pushItemsTick` sets no cooldown when nothing moved, so a hopper with nothing
/// to do tries again every tick, and no tick of it changes anything.
#[test]
fn an_empty_hopper_works_every_tick_and_does_nothing() {
    let l = load(&job(vec![set(3, 1, 3, "hopper[facing=down]")]));
    assert_eq!((l.ticks, l.active_ticks), (80, 0));
    for w in [Work::BlockEntityTick, Work::HopperIdle] {
        let a = l.work.iter().find(|a| a.work == w).unwrap();
        assert_eq!((a.per_tick, a.idle, a.active, a.peak, a.peak_tick), (1.0, 1.0, 0.0, 1, 0));
    }
    assert_eq!(l.per_tick(Work::BlockChange), 0.0);
    let c = l.causes(None, 3).into_iter().find(|c| c.work == Work::HopperIdle).unwrap();
    // Where it is in the design, not in the world.
    assert_eq!((c.what.as_str(), c.per_tick, c.share, c.places), ("hopper", 1.0, 1.0, 1));
    assert_eq!(c.worst, Some(Pos::new(3, 1, 3)));
}

/// Only the ticks where an item moves are active, and in those each clock moves one.
#[test]
fn hopper_clocks_are_active_when_they_move() {
    let l = load(&hopper_clocks(1));
    let moved = l.work.iter().find(|a| a.work == Work::HopperMoved).unwrap();
    assert!(l.active_ticks > 0 && l.active_ticks < l.ticks, "{l:?}");
    assert_eq!((moved.active, moved.idle, moved.peak), (1.0, 0.0, 1));
    assert_eq!(moved.per_tick, l.active_ticks as f64 / 80.0);
}

#[test]
fn a_part_of_a_design_is_told_by_itself() {
    let l = load(&hopper_clocks(3));
    let all = l.causes(None, 1);
    let one = l.causes(Some(Area::new(Pos::new(0, 0, 0), Pos::new(7, 3, 1))), 1);
    let ticks = |c: &[rdk_bench::cost::Cause]| c.iter().find(|c| c.work == Work::BlockEntityTick).unwrap().clone();
    assert_eq!((ticks(&all).per_tick, ticks(&all).places), (6.0, 6));
    assert_eq!((ticks(&one).per_tick, ticks(&one).places), (2.0, 2));
}

#[test]
fn two_designs_compare_by_work_and_by_items() {
    let (a, b) = (load(&hopper_clocks(1)), load(&hopper_clocks(3)));
    let c = compare(&a, &b, None, 2);
    assert_eq!((c.blocks.a, c.blocks.b, c.size), (2.0, 6.0, [[2, 1, 1], [2, 1, 5]]));
    assert_eq!(c.items, [("hopper".to_string(), 2, 6)]);
    assert_eq!(c.active_share.a, c.active_share.b);
    let (_, ticks) = c.work.iter().find(|(w, _)| *w == Work::BlockEntityTick).unwrap();
    assert_eq!((ticks.a, ticks.b), (2.0, 6.0));
    let s = c.shifts.iter().find(|s| s.work == Work::BlockEntityTick).unwrap();
    assert_eq!((s.what.as_str(), s.a, s.b), ("hopper", 2.0, 6.0));
    // Without measurements there is no time.
    assert_eq!(c.time, None);
    assert!(compare(&a, &a, None, 5).shifts.is_empty());
}

/// Each calibration design does the work it is there for, and goes on doing it.
#[test]
fn each_rig_does_its_work() {
    let want: BTreeMap<&str, (Work, &str, f64)> = BTreeMap::from([
        ("idle hoppers", (Work::HopperIdle, "hopper", 256.0)),
        ("idle hoppers under chests", (Work::HopperPull, "hopper", 256.0)),
        ("locked hoppers", (Work::HopperLocked, "hopper", 256.0)),
        ("hopper clocks", (Work::HopperMoved, "hopper", 1.0)),
        ("observer clocks", (Work::BlockTick, "observer", 1.0)),
        ("observer clocks with wire", (Work::NeighborUpdate, "redstone_wire", 1.0)),
        ("observer clocks with pistons", (Work::BlockEvent, "piston", 1.0)),
        ("furnaces", (Work::BlockEntityTick, "furnace", 256.0)),
        ("items at rest", (Work::EntityTick, "item", 49.0)),
        ("minecarts", (Work::EntityTick, "minecart", 49.0)),
        ("armor stands", (Work::EntityTick, "armor_stand", 49.0)),
        ("pigs without a mind", (Work::EntityTick, "pig", 49.0)),
        ("pigs", (Work::EntityTick, "pig", 49.0)),
        ("few pigs", (Work::EntityTick, "pig", 9.0)),
    ]);
    let rigs = rigs();
    assert_eq!(rigs.len(), want.len());
    for (name, job) in rigs {
        let l = load(&Job { ticks: 80, ..job });
        let (work, what, least) = want[name];
        let per_tick = l.causes(None, 99).into_iter().filter(|c| c.work == work && c.what == what).map(|c| c.per_tick);
        let per_tick: f64 = per_tick.sum();
        assert!(per_tick >= least, "{name}: {per_tick} {} a tick of {what}, not {least}", work.name());
    }
}

#[test]
fn what_cannot_be_counted_is_refused() {
    let mut w = World::sim(data(), 1, Vec::new());
    assert!(count(&mut w, &Job { ticks: 0, ..job(vec![]) }).is_err());
}

/// A load of so much work a tick in 10 ticks, 2 of them active, that do all of it.
fn made(work: &[(Work, &str, u64)]) -> Load {
    let row = |&(work, what, n): &(Work, &str, u64)| Row {
        work,
        what: what.into(),
        pos: Some(Pos::ZERO),
        idle: 0,
        active: 10 * n,
    };
    Load {
        bulk: Bulk::default(),
        ticks: 10,
        active_ticks: 2,
        work: Vec::new(),
        notes: Vec::new(),
        rows: work.iter().map(row).collect(),
    }
}

fn timed(ns: f64) -> Timing {
    let mut t = Timing { java: "Java 25".into(), ..Timing::default() };
    t.whole.added = Spread { median: ns, low: ns - 1.0, high: ns + 1.0 };
    t
}

/// Fits rates to loads and the times they are said to take.
fn fit(samples: &[(Load, f64)]) -> Rates {
    let times: Vec<Timing> = samples.iter().map(|s| timed(s.1)).collect();
    let made = samples.iter().zip(&times).enumerate();
    Rates::fit(made.map(|(i, ((l, _), t))| (Sample::new(&i.to_string(), l, t), t)).collect()).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

/// A neighbour update of 20 ns, a block tick of 50 and a furnace of 7.
#[test]
fn rates_come_back_out_of_the_samples_made_with_them() {
    use Work::{BlockEntityTick, BlockTick, EntityTick, LightStep, NeighborUpdate};
    let r = fit(&[
        (made(&[(NeighborUpdate, "stone", 100), (BlockTick, "observer", 10)]), 2500.0),
        (made(&[(NeighborUpdate, "stone", 30), (BlockTick, "observer", 40)]), 2600.0),
        (made(&[(BlockEntityTick, "furnace", 100), (BlockTick, "observer", 10)]), 1200.0),
        (made(&[(BlockEntityTick, "furnace", 200), (NeighborUpdate, "stone", 5)]), 1500.0),
    ]);
    for (term, ns) in [("neighbor_update", 20.0), ("block_tick", 50.0), ("block_entity_tick furnace", 7.0)] {
        assert!(close(r.ns[term], ns), "{term}: {}", r.ns[term]);
    }
    assert_eq!(r.entangled, Vec::<String>::new());
    let miss = r.miss.unwrap();
    assert!(miss.samples == 4 && miss.worst < 1e-3, "{miss:?}");

    let e = r.estimate(&made(&[(NeighborUpdate, "dirt", 10), (EntityTick, "pig", 3), (LightStep, "", 9)]));
    // All of the work is in 2 of the 10 ticks.
    assert!(close(e.ns, 200.0) && close(e.active_ns, 1000.0) && e.idle_ns == 0.0, "{e:?}");
    assert_eq!(e.unrated, [("entity_tick pig".to_string(), 3.0)]);
    assert_eq!(e.outside, [LightStep]);
}

/// Work that always comes together has a sum but no rates of its own.
#[test]
fn work_that_comes_together_is_told_of() {
    use Work::{BlockChange, BlockTick, NeighborUpdate};
    let both = |n| made(&[(BlockChange, "observer", n), (BlockTick, "observer", n)]);
    let r = fit(&[(both(10), 1000.0), (both(20), 2000.0), (made(&[(NeighborUpdate, "stone", 50)]), 500.0)]);
    assert_eq!(r.entangled, ["block_change", "block_tick"]);
    assert!(close(r.ns["block_change"] + r.ns["block_tick"], 100.0));
}

/// A design that seems to save time does not make its work take less than none.
#[test]
fn no_rate_is_below_zero() {
    let r = fit(&[
        (made(&[(Work::HopperIdle, "hopper", 100)]), -30.0),
        (made(&[(Work::BlockTick, "observer", 10)]), 500.0),
    ]);
    assert_eq!(r.ns["hopper_idle"], 0.0);
    assert!(close(r.ns["block_tick"], 50.0));
    // Neither sample can be reckoned from the other.
    assert_eq!(r.miss, None);
}

#[test]
fn samples_of_different_games_do_not_mix() {
    let l = made(&[(Work::BlockTick, "observer", 10)]);
    let (a, mut b) = (timed(500.0), timed(500.0));
    b.mods.insert("lithium".into(), "0.26".into());
    assert!(Rates::fit(vec![(Sample::new("a", &l, &a), &a), (Sample::new("b", &l, &b), &b)]).is_err());
    assert!(Rates::fit(Vec::new()).is_err());
}

/// Counts and times every calibration design and keeps the rates for the profile. Slow, needs
/// Java, and nothing else should run on the machine:
/// `cargo test --release -p rdk-bench --test cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn calibrates_on_the_real_game() {
    use rdk_real::{Instance, Profile, Server, home};
    let home = home();
    let profile = Profile::load(&home, PROFILE).expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    let mut server = Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server");
    let mut done = Vec::new();
    for (name, job) in rigs() {
        let l = load(&job);
        let t = time(&mut server, &data(), &job, &plan(&job)).expect(name);
        let s = Sample::new(name, &l, &t);
        eprintln!("{name}: {:.0} ns a tick, give or take {:.0}; {:?}", s.ns, s.spread, t.notes);
        done.push((s, t));
    }
    let rates = Rates::fit(done.iter().map(|(s, t)| (s.clone(), t)).collect()).expect("rates");
    eprintln!("{:#?}\nentangled: {:?}\nmiss: {:?}", rates.ns, rates.entangled, rates.miss);
    rates.save(PROFILE).expect("saved");
    assert!(rates.ns.values().any(|&ns| ns > 0.0));
}
