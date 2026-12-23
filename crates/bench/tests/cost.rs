//! What a design costs, checked on small machines whose work follows from the game's code, and on
//! made-up times whose rates are known.

use rdk_bench::cost::{Bulk, Job, Load, Rates, Sample, Verdict, compare, count, plan, proofs, rigs, time};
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
    assert_eq!((l.ticks, l.active_ticks, l.blocked_ticks), (80, 0, 0));
    assert_eq!(l.unseen(), ["working", "full"]);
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

/// `block` with `n` slots of `count` stones.
fn stones(block: &str, n: usize, count: u32) -> String {
    let one = |i| format!("{{Slot:{i}b,id:\"minecraft:stone\",count:{count}}}");
    format!("{block}{{Items:[{}]}}", (0..n).map(one).collect::<Vec<_>>().join(","))
}

/// The same line waits when empty, works while items go down it, and is held up once its barrel is
/// full: three states with three loads, and the busiest tick apart from the mean.
#[test]
fn waiting_working_and_full_are_told_apart() {
    let line = |above: &str, held: &str, below: &str| {
        let ops = vec![set(3, 3, 3, above), set(3, 1, 3, below), set(3, 2, 3, held)];
        load(&Job { settle: 40, ..job(ops) })
    };
    let states = |l: &Load| (l.idle_ticks(), l.active_ticks, l.blocked_ticks);
    let empty = line("barrel", "hopper", "barrel");
    assert_eq!(states(&empty), (80, 0, 0));
    let working = line(&stones("barrel", 27, 64), "hopper", "barrel");
    assert_eq!(states(&working), (70, 10, 0), "it moves an item every 8 ticks");
    let slots = working.work.iter().find(|a| a.work == Work::ContainerSlot).unwrap();
    assert!(slots.idle == 0.0 && slots.active > 0.0 && slots.peak as f64 >= 7.9 * slots.per_tick, "{slots:?}");
    let full = line(&stones("barrel", 27, 64), &stones("hopper", 5, 64), &stones("barrel", 27, 64));
    assert_eq!(states(&full), (0, 0, 80));
    let slots = full.work.iter().find(|a| a.work == Work::ContainerSlot).unwrap();
    assert!(slots.blocked >= 27.0 && slots.idle == 0.0 && slots.active == 0.0, "{slots:?}");
    assert_eq!(full.unseen(), ["working", "waiting"]);
}

/// Pairs of designs, the lighter first, whose order follows from what the game's code goes through.
/// Each says so by itself, with no weights.
#[test]
fn the_lighter_of_two_designs_is_told() {
    let clock = |x, z| [set(x, 1, z, "observer[facing=east]"), set(x + 1, 1, z, "observer[facing=west]")];
    let clocked = |then: Vec<Op>| job(then.into_iter().chain(clock(0, 3)).collect());
    let item = |x: f64, z: f64, count: u32| Op::Summon {
        entity: "item".into(),
        pos: [x, 1.0, z],
        nbt: Some(format!("{{Item:{{id:\"minecraft:stone\",count:{count}}},Age:-32768}}")),
    };
    let floor = || Op::Fill {
        from: Pos::new(0, 0, 0),
        to: Pos::new(7, 0, 7),
        state: "stone".into(),
        only: None,
        strict: false,
    };
    let under = |cover: &str| job(vec![set(3, 1, 3, "hopper[facing=down]"), set(3, 2, 3, cover)]);
    let holding = |cover: &str| job(vec![set(3, 2, 3, cover), set(3, 1, 3, &stones("hopper[facing=down]", 5, 1))]);
    let pig = |x: f64, z: f64| Op::Summon { entity: "pig".into(), pos: [x, 1.0, z], nbt: Some("{NoAI:1b}".into()) };
    let double = |a: &str| {
        vec![
            set(3, 1, 3, a),
            set(3, 2, 3, "chest[facing=north,type=right]"),
            set(2, 2, 3, "chest[facing=north,type=left]"),
        ]
    };
    // Dirt that does not fit among the hopper's stones.
    let dirt = stones("barrel", 27, 1).replace("stone", "dirt");
    let pushed = |n: i32| {
        clocked(
            (3..3 + n)
                .map(|x| set(x, 1, 3, "slime_block"))
                .chain([set(2, 1, 3, "sticky_piston[facing=east]")])
                .collect(),
        )
    };
    let pairs: Vec<(&str, Job, Job)> = vec![
        // `suckInItems`: a full block above ends the search for items.
        ("a covered hopper and an open one", under("stone"), under("air")),
        // `getSlots`: none of a composter, 54 of a double chest.
        ("a hopper under a composter and under a double chest", under("composter"), job(double("hopper[facing=down]"))),
        // `tryMoveItems` ends at a locked hopper before it looks at anything.
        (
            "a locked hopper and an idle one",
            job(vec![set(3, 0, 3, "redstone_block"), set(3, 1, 3, "hopper[enabled=false]")]),
            job(vec![set(3, 0, 3, "redstone_block"), set(3, 2, 3, "hopper")]),
        ),
        // `tryTakeInItemFromSlot` takes every stack out and puts it back.
        ("a sorter's hopper under an empty barrel and under one of other items", holding("barrel"), holding(&dirt)),
        // `isFullContainer` goes through all 27 slots, every tick.
        (
            "a hopper held up by a full hopper and by a full barrel",
            job(vec![
                set(3, 3, 3, "stone"),
                set(3, 1, 3, &stones("hopper[facing=down]", 5, 64)),
                set(3, 0, 3, "stone"),
                set(3, 2, 3, &stones("hopper[facing=down]", 5, 64)),
            ]),
            job(vec![
                set(3, 3, 3, "stone"),
                set(3, 1, 3, &stones("barrel", 27, 64)),
                set(3, 0, 3, &stones("hopper[facing=down]", 5, 64)),
                set(3, 2, 3, &stones("hopper[facing=down]", 5, 64)),
            ]),
        ),
        // Each entity ticks by itself, whatever its stack.
        (
            "a stack of 16 and 16 items",
            job(vec![floor(), item(3.5, 3.5, 16)]),
            job([floor()]
                .into_iter()
                .chain((0..16).map(|i| item(0.5 + f64::from(i % 4), 0.5 + f64::from(i / 4), 1)))
                .collect()),
        ),
        // `pushEntities`: each shoves each of the others.
        (
            "pigs apart and pigs in one place",
            job(vec![floor(), pig(1.5, 1.5), pig(1.5, 5.5), pig(5.5, 1.5), pig(5.5, 5.5)]),
            job(vec![floor(), pig(3.5, 3.5), pig(3.5, 3.5), pig(3.5, 3.5), pig(3.5, 3.5)]),
        ),
        // `RedstoneLampBlock.neighborChanged` asks for signals; stone does not.
        (
            "a clock by a stone and by a lamp",
            clocked(vec![set(2, 1, 3, "stone")]),
            clocked(vec![set(2, 1, 3, "redstone_lamp")]),
        ),
        // Every block pushed is two changes and a `PistonMovingBlockEntity`.
        ("a piston that pushes one block and one that pushes three", pushed(1), pushed(3)),
        // Furnaces tick with nothing in them (`AbstractFurnaceBlockEntity.serverTick`), barrels do not.
        (
            "barrels and furnaces",
            job(vec![set(1, 1, 1, "barrel"), set(3, 1, 1, "barrel")]),
            job(vec![set(1, 1, 1, "furnace"), set(3, 1, 1, "furnace")]),
        ),
    ];
    let mut wrong = Vec::new();
    for (name, light, heavy) in &pairs {
        let (a, b) = (load(light), load(heavy));
        let told = (compare(&a, &b, None, 3).verdict, compare(&b, &a, None, 3).verdict);
        if told != (Verdict::Less(0), Verdict::Less(1)) {
            let c = compare(&a, &b, None, 3);
            wrong.push(format!("{name}: {:?}\n{:?}", told.0, c.shifts));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));

    // Ten idle hoppers or a clock: that takes weights, so nothing is claimed without them.
    let hoppers = job((0..5).flat_map(|x| [set(x, 1, 0, "hopper"), set(x, 1, 2, "hopper")]).collect());
    let c = compare(&load(&hoppers), &load(&clocked(Vec::new())), None, 3);
    assert!(matches!(&c.verdict, Verdict::Open(why) if why.contains("without rates")), "{:?}", c.verdict);
    assert_eq!(compare(&load(&hoppers), &load(&hoppers), None, 3).verdict, Verdict::Same);
}

/// Each calibration design does the work it is there for, and goes on doing it.
#[test]
fn each_rig_does_its_work() {
    let want: BTreeMap<&str, (Work, &str, f64)> = BTreeMap::from([
        ("idle hoppers", (Work::HopperIdle, "hopper", 256.0)),
        ("idle hoppers under chests", (Work::HopperPull, "hopper", 256.0)),
        ("idle hoppers under composters", (Work::HopperPull, "hopper", 256.0)),
        ("covered hoppers", (Work::HopperIdle, "hopper", 256.0)),
        ("hoppers that pass items on", (Work::HopperMoved, "hopper", 30.0)),
        ("full hoppers", (Work::HopperBlocked, "hopper", 256.0)),
        ("hoppers offered what they do not take", (Work::ItemOffer, "hopper", 64.0 * 27.0)),
        ("locked hoppers", (Work::HopperLocked, "hopper", 256.0)),
        ("hopper clocks", (Work::HopperMoved, "hopper", 1.0)),
        ("observer clocks", (Work::BlockTick, "observer", 1.0)),
        ("repeater clocks", (Work::BlockTick, "repeater", 5.0)),
        ("comparator clocks", (Work::BlockTick, "comparator", 5.0)),
        ("observer clocks with wire", (Work::NeighborUpdate, "redstone_wire", 1.0)),
        ("observer clocks with wire between walls", (Work::WireStep, "redstone_wire", 1.0)),
        ("observer clocks with lamps", (Work::SignalLook, "redstone_lamp", 1.0)),
        ("observer clocks with pistons", (Work::BlockEvent, "piston", 1.0)),
        ("furnaces", (Work::BlockEntityTick, "furnace", 256.0)),
        ("items at rest", (Work::EntityTick, "item", 49.0)),
        ("items that hover", (Work::EntityMove, "item", 49.0)),
        ("items at rest in a crowd", (Work::EntityLook, "hopper", 16.0 * 196.0)),
        ("minecarts", (Work::EntityTick, "minecart", 49.0)),
        ("armor stands", (Work::EntityTick, "armor_stand", 49.0)),
        ("pigs without a mind", (Work::EntityTick, "pig", 49.0)),
        ("pigs in a crowd", (Work::EntityPush, "pig", 16.0 * 12.0)),
        ("pigs", (Work::MobThink, "pig", 49.0)),
        ("few pigs", (Work::EntityTick, "pig", 9.0)),
    ]);
    let rigs = rigs();
    assert_eq!(rigs.len(), want.len());
    for (name, job) in rigs {
        let l = load(&Job { settle: 16, ticks: 40, ..job });
        let (work, what, least) = want[name];
        let per_tick = l.causes(None, 99).into_iter().filter(|c| c.work == work && c.what == what).map(|c| c.per_tick);
        let per_tick: f64 = per_tick.sum();
        assert!(per_tick >= least, "{name}: {per_tick} {} a tick of {what}, not {least}", work.name());
    }
}

/// The designs that prove the rates do nothing that has none, and go on doing it.
#[test]
fn each_proof_does_what_the_rigs_do() {
    let sample = |name: &str, job: &Job| -> BTreeMap<String, f64> {
        let l = load(&Job { settle: 16, ticks: 40, ..job.clone() });
        let lacks: Vec<_> = l.notes.iter().filter(|n| !n.contains("drawn by chance")).collect();
        assert!(lacks.is_empty(), "{name}: {lacks:?}");
        Sample::new(name, &l, &timed(1.0)).work
    };
    // Made-up rates from 5 to 400 ns, and clocks that are off by up to 4% either way.
    let ns = |term: &str| 5.0 + (term.bytes().fold(7u32, |h, b| h.wrapping_mul(31) + u32::from(b)) % 396) as f64;
    let made = |name: &str, work: BTreeMap<String, f64>, off: f64| {
        let time = work.iter().map(|(t, n)| n * ns(t)).sum::<f64>() * off;
        Sample { name: name.into(), work, ns: time, spread: 0.02 * time, clear: true, doubts: Vec::new() }
    };
    let clock = timed(1.0);
    let rigs: Vec<_> = rigs()
        .iter()
        .enumerate()
        .map(|(i, (n, j))| (made(n, sample(n, j), [0.96, 1.03, 1.0, 1.04, 0.98][i % 5]), &clock))
        .collect();
    let rated: std::collections::BTreeSet<String> = rigs.iter().flat_map(|(s, _)| s.work.keys().cloned()).collect();
    let mut rates = Rates::fit(rigs).unwrap();
    let mut others = Vec::new();
    for (name, job) in proofs() {
        let work = sample(name, &job);
        others.push(made(name, work.clone(), 1.0));
        assert!(work.len() > 3, "{name}: {work:?}");
        let missing: Vec<_> = work.keys().filter(|w| !rated.contains(*w)).collect();
        assert!(missing.is_empty(), "{name} does {missing:?}, which no rig does");
    }
    // So the rigs tell enough of the rates apart to reckon other designs.
    rates.prove(&others);
    let miss = rates.miss.unwrap();
    println!("{miss:?} {:?}\nentangled {:?}", rates.proofs, rates.entangled);
    assert!(miss.samples == others.len() && miss.worst < 0.25, "{miss:?} {:?}", rates.proofs);
}

#[test]
fn what_cannot_be_counted_is_refused() {
    let mut w = World::sim(data(), 1, Vec::new());
    assert!(count(&mut w, &Job { ticks: 0, ..job(vec![]) }).is_err());
    // An input that does nothing measures another machine than was meant.
    let press = Op::Use { at: Pos::new(1, 1, 1), face: None, item: None, sneak: false };
    let used = Job { during: vec![press, Op::Tick { n: 10 }], ticks: 0, ..job(vec![]) };
    assert!(count(&mut w, &used).unwrap_err().to_string().contains("failed"));
}

/// A button pressed as counting starts is part of what is counted.
#[test]
fn a_machine_is_counted_as_it_is_used() {
    let start = vec![set(1, 0, 1, "stone"), set(1, 1, 1, "stone_button[face=floor]")];
    let press = Op::Use { at: Pos::new(1, 1, 1), face: None, item: None, sneak: false };
    let l = load(&Job { during: vec![press, Op::Tick { n: 30 }], ticks: 10, ..job(start) });
    assert_eq!((l.ticks, l.active_ticks, l.per_tick(Work::BlockTick)), (40, 2, 1.0 / 40.0));
}

/// A load of so much work a tick in 10 ticks, 2 of them active, that do all of it.
fn made(work: &[(Work, &str, u64)]) -> Load {
    let row = |&(work, what, n): &(Work, &str, u64)| Row {
        work,
        what: what.into(),
        pos: Some(Pos::ZERO),
        idle: 0,
        blocked: 0,
        active: 10 * n,
    };
    Load {
        bulk: Bulk::default(),
        ticks: 10,
        active_ticks: 2,
        blocked_ticks: 0,
        // The first tick does three of the ten parts, the second seven.
        each: [3, 7].map(|part| work.iter().enumerate().map(|(i, w)| (i as u32, part * w.2)).collect()).into(),
        kinds: work.iter().map(|w| (w.0, w.1.to_string())).collect(),
        inert: Default::default(),
        work: Vec::new(),
        notes: Vec::new(),
        rows: work.iter().map(row).collect(),
    }
}

fn timed(ns: f64) -> Timing {
    let mut t = Timing { java: "Java 25".into(), ..Timing::default() };
    t.whole.added = Spread { median: ns, low: ns - 1.0, high: ns + 1.0 };
    t.whole.clear = true;
    (t.machine, t.when) = ("a machine".into(), "2026-12-23".into());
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
    assert!(close(e.peak_ns, 1400.0) && e.peak_tick == 1, "{e:?}");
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

/// A block tick of 50 ns and a furnace of 7, tried on two designs that take a tenth and a fifth more
/// than that comes to.
fn proven() -> Rates {
    use Work::{BlockEntityTick, BlockTick, NeighborUpdate};
    let mut r =
        fit(&[(made(&[(BlockTick, "observer", 10)]), 500.0), (made(&[(BlockEntityTick, "furnace", 100)]), 700.0)]);
    let one = |name: &str, work: &[(Work, &str, u64)], ns: f64| Sample::new(name, &made(work), &timed(ns));
    let mut noise = one("noise", &[(BlockTick, "observer", 1)], 50.0);
    noise.clear = false;
    r.prove(&[
        one("a", &[(BlockTick, "observer", 10), (BlockEntityTick, "furnace", 100)], 1200.0 * 1.1),
        one("b", &[(BlockTick, "observer", 20)], 1200.0),
        one("c", &[(NeighborUpdate, "stone", 1)], 5.0),
        noise,
    ]);
    r
}

#[test]
fn rates_are_proven_by_designs_they_were_not_made_from() {
    let r = proven();
    let miss = r.miss.unwrap();
    assert!(miss.samples == 2 && close(miss.worst, 1.0 / 6.0), "{miss:?}");
    assert_eq!(r.proofs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(r.doubts.iter().filter(|d| d.contains("proves nothing")).count(), 2, "{:?}", r.doubts);
    let mut none = fit(&[(made(&[(Work::BlockTick, "observer", 10)]), 500.0)]);
    none.prove(&[]);
    assert!(none.miss.is_none() && none.doubts == ["no other design was timed to prove them"], "{none:?}");
}

/// Rates order two designs only where they are surer than the difference, and never past work that
/// has no rate.
#[test]
fn rates_order_only_what_they_can() {
    use Work::{BlockEntityTick, BlockTick, FluidTick};
    let r = proven();
    let told = |a: &[(Work, &str, u64)], b: &[(Work, &str, u64)]| compare(&made(a), &made(b), Some(&r), 3).verdict;
    let (clock, furnaces) = ([(BlockTick, "observer", 10)], [(BlockEntityTick, "furnace", 200)]);
    assert_eq!(told(&clock, &furnaces), Verdict::Quicker(0));
    assert_eq!(told(&furnaces, &clock), Verdict::Quicker(1));
    let near = [(BlockEntityTick, "furnace", 80)];
    assert!(matches!(told(&clock, &near), Verdict::Open(why) if why.contains("closer")));
    let wet = [(BlockTick, "observer", 10), (FluidTick, "water", 9)];
    assert!(matches!(told(&wet, &furnaces), Verdict::Open(why) if why.contains("fluid_tick")));
    // Work without a rate in the slower one only makes it slower.
    let wetter = [(BlockEntityTick, "furnace", 200), (FluidTick, "water", 9)];
    assert_eq!(told(&clock, &wetter), Verdict::Quicker(0));
}

/// What was timed under other mods or on another machine says nothing of this one, and what spoilt a
/// sample stays with the rates.
#[test]
fn rates_know_where_they_hold() {
    let mut r = proven();
    assert_eq!((r.machine.as_str(), r.when.as_str()), ("a machine", "2026-12-23"));
    let version = |m: &str| data().mods.iter().find(|(id, _)| id == m).map(|(_, v)| v.clone());
    r.mods = ["lithium", "moonrise", "alternate-current", "c2me", "vmp", "krypton", "letmedespawn"]
        .into_iter()
        .filter_map(|m| Some((m.to_string(), version(m)?)))
        .collect();
    assert_eq!(r.unfit(&data()), Vec::<String>::new());
    r.mods.insert("lithium".into(), "0.1".into());
    assert!(r.unfit(&data())[0].starts_with("lithium: measured with 0.1, the profile is "));

    // The same designs a tenth slower.
    let mut slower = r.clone();
    slower.samples.iter_mut().for_each(|s| s.ns *= 1.1);
    slower.proofs.clear();
    let apart = slower.against(&r);
    assert_eq!(apart.len(), r.samples.len());
    assert!(apart.iter().all(|(_, d)| close(*d, 0.1)), "{apart:?}");

    let l = made(&[(Work::BlockTick, "observer", 10)]);
    let mut t = timed(500.0);
    t.doubts.push("The machine was busy.".into());
    let r = Rates::fit(vec![(Sample::new("clocks", &l, &t), &t)]).unwrap();
    assert_eq!(r.doubts, ["clocks: The machine was busy."]);
}

#[test]
fn samples_of_different_games_do_not_mix() {
    let l = made(&[(Work::BlockTick, "observer", 10)]);
    let (a, mut b) = (timed(500.0), timed(500.0));
    b.mods.insert("lithium".into(), "0.26".into());
    assert!(Rates::fit(vec![(Sample::new("a", &l, &a), &a), (Sample::new("b", &l, &b), &b)]).is_err());
    assert!(Rates::fit(Vec::new()).is_err());
}

/// Counts and times every calibration design, tries the rates on the proofs and keeps them for the
/// profile. Slow and needs Java. Nothing else should run on the machine; a server that has to stay
/// up is told of, and spoils the rates only when it is busy. `RDK_FORCE=1` keeps doubtful rates too:
/// `cargo test --release -p rdk-bench --test cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn calibrates_on_the_real_game() {
    use rdk_real::{Instance, Profile, Server, home};
    let home = home();
    let profile = Profile::load(&home, PROFILE).expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    let mut server = Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server");
    let began = std::time::Instant::now();
    let mut run = |list: &[(&'static str, Job)]| -> Vec<(Sample, Timing)> {
        let all = list.len();
        let mut done = Vec::new();
        for (i, (name, job)) in list.iter().enumerate() {
            let from = std::time::Instant::now();
            let l = load(job);
            let t = time(&mut server, &data(), job, &plan(job)).expect(name);
            let s = Sample::new(name, &l, &t);
            eprintln!(
                "{}/{all} {name}: {:.0} ns a tick, give or take {:.0}{}; took {:.0} s, {:.0} s in all; {:?} {:?}",
                i + 1,
                s.ns,
                s.spread,
                if s.clear { "" } else { ", not told from noise" },
                from.elapsed().as_secs_f64(),
                began.elapsed().as_secs_f64(),
                t.notes,
                t.doubts,
            );
            done.push((s, t));
        }
        done
    };
    let (rigs, proofs) = (rigs(), proofs());
    let list: Vec<_> = rigs.iter().chain(&proofs).cloned().collect();
    let mut samples = run(&list);
    // Other programs come and go in minutes, so what they spoilt is timed again after the rest.
    for _ in 0..2 {
        let spoilt: Vec<usize> = (0..list.len()).filter(|&i| !samples[i].1.doubts.is_empty()).collect();
        eprintln!("{} of {} are doubtful", spoilt.len(), list.len());
        let again = run(&spoilt.iter().map(|&i| list[i].clone()).collect::<Vec<_>>());
        spoilt.into_iter().zip(again).for_each(|(i, s)| samples[i] = s);
    }
    let proven: Vec<Sample> = samples.split_off(rigs.len()).into_iter().map(|(s, _)| s).collect();
    let mut rates = Rates::fit(samples.iter().map(|(s, t)| (s.clone(), t)).collect()).expect("rates");
    rates.prove(&proven);
    eprintln!("{:#?}\nentangled: {:?}", rates.ns, rates.entangled);
    for (s, _) in &samples {
        let reckoned: f64 = s.work.iter().map(|(w, n)| n * rates.ns[w]).sum();
        eprintln!("made from {}: timed {:.0} ns, reckoned {reckoned:.0}", s.name, s.ns);
    }
    for p in &rates.proofs {
        eprintln!("{}: timed {:.0} ns, give or take {:.0}; reckoned {:.0}", p.name, p.timed, p.spread, p.reckoned);
    }
    eprintln!("miss: {:?}\ndoubts: {:#?}", rates.miss, rates.doubts);
    let sure = rates.doubts.is_empty();
    if let Some(before) = Rates::load(PROFILE).expect("the rates before") {
        let mut apart = rates.against(&before);
        apart.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        let part = |i: usize| apart.get(i).map_or(0.0, |a| 100.0 * a.1.abs());
        eprintln!(
            "against the run of {}: {:.0}% apart as a rule, {:.0}% at worst",
            before.when,
            part(apart.len() / 2),
            part(0)
        );
        apart.iter().take(5).for_each(|(name, d)| eprintln!("  {name}: {:+.0}%", 100.0 * d));
    }
    if sure || std::env::var_os("RDK_FORCE").is_some() {
        rates.save(PROFILE).expect("saved");
        eprintln!("kept in {}", Rates::path(PROFILE).display());
        // On one line, to be taken to where the tools run.
        eprintln!("RATES {}", serde_json::to_string(&rates).unwrap());
    }
    assert!(rates.ns.values().any(|&ns| ns > 0.0));
    assert!(sure, "the rates are doubtful, so they were kept only if RDK_FORCE is set");
}
