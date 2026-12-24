use rdk_bench::cost::{Bulk, Job, Load, Rates, Sample, Verdict, compare, count, plan, proofs, rigs, time};
use rdk_bench::{Op, Setup, World, game_data};
use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Pos, Volume};
use rdk_real::timing::{Spread, Timing};
use rdk_sim::meter::{Row, Work};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

const PROFILE: &str = rdk_core::standard::NAME;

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

fn hopper_clocks(n: i32) -> Job {
    let mut ops = Vec::new();
    for z in 0..n {
        ops.push(set(0, 1, 2 * z, "hopper[facing=east]"));
        ops.push(set(1, 1, 2 * z, "hopper[facing=west]"));
        ops.push(Op::Insert { at: Pos::new(0, 1, 2 * z), item: "stone".into(), count: Some(1), slot: None });
    }
    job(ops)
}

/// The air around a design does not count for its size, and a door is two blocks but one item.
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

/// `HopperBlockEntity.pushItemsTick` sets no cooldown when nothing moved, so an idle hopper tries
/// again every tick.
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
    // Relative to the design, not the world.
    assert_eq!((c.what.as_str(), c.per_tick, c.share, c.places), ("hopper", 1.0, 1.0, 1));
    assert_eq!(c.worst, Some(Pos::new(3, 1, 3)));
}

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
    assert_eq!(c.time, None);
    assert!(compare(&a, &a, None, 5).shifts.is_empty());
}

fn stones(block: &str, n: usize, count: u32) -> String {
    let one = |i| format!("{{Slot:{i}b,id:\"minecraft:stone\",count:{count}}}");
    format!("{block}{{Items:[{}]}}", (0..n).map(one).collect::<Vec<_>>().join(","))
}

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

/// The lighter design comes first. The order follows from the game's code, without any rates.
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
    // The dirt does not fit among the hopper's stones.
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
        // `getSlots`: none for a composter, 54 for a double chest.
        ("a hopper under a composter and under a double chest", under("composter"), job(double("hopper[facing=down]"))),
        // `tryMoveItems` returns at a locked hopper before it checks anything.
        (
            "a locked hopper and an idle one",
            job(vec![set(3, 0, 3, "redstone_block"), set(3, 1, 3, "hopper[enabled=false]")]),
            job(vec![set(3, 0, 3, "redstone_block"), set(3, 2, 3, "hopper")]),
        ),
        // `tryTakeInItemFromSlot` takes every stack out and puts it back.
        ("a sorter's hopper under an empty barrel and under one of other items", holding("barrel"), holding(&dirt)),
        // `isFullContainer` checks all 27 slots every tick.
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
        // Each entity ticks once, whatever its stack size.
        (
            "a stack of 16 and 16 items",
            job(vec![floor(), item(3.5, 3.5, 16)]),
            job([floor()]
                .into_iter()
                .chain((0..16).map(|i| item(0.5 + f64::from(i % 4), 0.5 + f64::from(i / 4), 1)))
                .collect()),
        ),
        // `pushEntities`: each pushes every other.
        (
            "pigs apart and pigs in one place",
            job(vec![floor(), pig(1.5, 1.5), pig(1.5, 5.5), pig(5.5, 1.5), pig(5.5, 5.5)]),
            job(vec![floor(), pig(3.5, 3.5), pig(3.5, 3.5), pig(3.5, 3.5), pig(3.5, 3.5)]),
        ),
        // `RedstoneLampBlock.neighborChanged` reads signals; stone does not.
        (
            "a clock by a stone and by a lamp",
            clocked(vec![set(2, 1, 3, "stone")]),
            clocked(vec![set(2, 1, 3, "redstone_lamp")]),
        ),
        // Each pushed block is two changes and a `PistonMovingBlockEntity`.
        ("a piston that pushes one block and one that pushes three", pushed(1), pushed(3)),
        // Empty furnaces tick too (`AbstractFurnaceBlockEntity.serverTick`), barrels do not.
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

    // Comparing ten idle hoppers with a clock takes rates, so there is no verdict without them.
    let hoppers = job((0..5).flat_map(|x| [set(x, 1, 0, "hopper"), set(x, 1, 2, "hopper")]).collect());
    let c = compare(&load(&hoppers), &load(&clocked(Vec::new())), None, 3);
    assert!(matches!(&c.verdict, Verdict::Open(why) if why.contains("without rates")), "{:?}", c.verdict);
    assert_eq!(compare(&load(&hoppers), &load(&hoppers), None, 3).verdict, Verdict::Same);
}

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

#[test]
fn each_proof_does_what_the_rigs_do() {
    let sample = |name: &str, job: &Job| -> BTreeMap<String, f64> {
        let l = load(&Job { settle: 16, ticks: 40, ..job.clone() });
        let lacks: Vec<_> = l.notes.iter().filter(|n| !n.contains("drawn by chance")).collect();
        assert!(lacks.is_empty(), "{name}: {lacks:?}");
        Sample::new(name, &l, &timed(1.0)).work
    };
    // Invented rates from 5 to 400 ns, and measurements that are off by up to 4% either way.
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
    // The rigs separate the rates well enough to estimate other designs.
    rates.prove(&others);
    let miss = rates.miss.unwrap();
    println!("{miss:?} {:?}\nentangled {:?}", rates.proofs, rates.entangled);
    assert!(miss.samples == others.len() && miss.worst < 0.25, "{miss:?} {:?}", rates.proofs);
}

#[test]
fn what_cannot_be_counted_is_refused() {
    let mut w = World::sim(data(), 1, Vec::new());
    assert!(count(&mut w, &Job { ticks: 0, ..job(vec![]) }).is_err());
    // An input that does nothing would measure a different machine than intended.
    let press = Op::Use { at: Pos::new(1, 1, 1), face: None, item: None, sneak: false };
    let used = Job { during: vec![press, Op::Tick { n: 10 }], ticks: 0, ..job(vec![]) };
    assert!(count(&mut w, &used).unwrap_err().to_string().contains("failed"));
}

#[test]
fn a_machine_is_counted_as_it_is_used() {
    let start = vec![set(1, 0, 1, "stone"), set(1, 1, 1, "stone_button[face=floor]")];
    let press = Op::Use { at: Pos::new(1, 1, 1), face: None, item: None, sneak: false };
    let l = load(&Job { during: vec![press, Op::Tick { n: 30 }], ticks: 10, ..job(start) });
    assert_eq!((l.ticks, l.active_ticks, l.per_tick(Work::BlockTick)), (40, 2, 1.0 / 40.0));
}

/// `work` is per tick over 10 ticks, but all of it happens in the 2 active ones.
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
        // The first active tick does 3 tenths of the work, the second 7.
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

fn fit(samples: &[(Load, f64)]) -> Rates {
    let times: Vec<Timing> = samples.iter().map(|s| timed(s.1)).collect();
    let made = samples.iter().zip(&times).enumerate();
    Rates::fit(made.map(|(i, ((l, _), t))| (Sample::new(&i.to_string(), l, t), t)).collect()).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

/// A neighbour update takes 20 ns, a block tick 50 and a furnace 7.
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

/// Kinds of work that always occur together have a known sum but no separate rates.
#[test]
fn work_that_comes_together_is_told_of() {
    use Work::{BlockChange, BlockTick, NeighborUpdate};
    let both = |n| made(&[(BlockChange, "observer", n), (BlockTick, "observer", n)]);
    let r = fit(&[(both(10), 1000.0), (both(20), 2000.0), (made(&[(NeighborUpdate, "stone", 50)]), 500.0)]);
    assert_eq!(r.entangled, ["block_change", "block_tick"]);
    assert!(close(r.ns["block_change"] + r.ns["block_tick"], 100.0));
}

#[test]
fn no_rate_is_below_zero() {
    let r = fit(&[
        (made(&[(Work::HopperIdle, "hopper", 100)]), -30.0),
        (made(&[(Work::BlockTick, "observer", 10)]), 500.0),
    ]);
    assert_eq!(r.ns["hopper_idle"], 0.0);
    assert!(close(r.ns["block_tick"], 50.0));
    // Neither sample can be estimated from the other.
    assert_eq!(r.miss, None);
}

/// A block tick takes 50 ns and a furnace 7. The two designs used as proof take a tenth and a fifth
/// longer than these rates predict.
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

/// Rates decide only when the difference exceeds their error, and never when the faster design has
/// work without a rate.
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
    // Work without a rate in the slower design only makes it slower.
    let wetter = [(BlockEntityTick, "furnace", 200), (FluidTick, "water", 9)];
    assert_eq!(told(&clock, &wetter), Verdict::Quicker(0));
}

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

/// Times every calibration design, tests the rates on the proofs and saves them for the profile.
/// Ignored because it is slow, needs Java and an otherwise idle machine. `RDK_FORCE=1` saves
/// doubtful rates too.
/// `cargo test --release -p rdk-bench --test cost -- --ignored --nocapture`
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
    // Other programs come and go within minutes, so disturbed samples are repeated after the rest.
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
        // On one line, so that it can be copied to another machine.
        eprintln!("RATES {}", serde_json::to_string(&rates).unwrap());
    }
    assert!(rates.ns.values().any(|&ns| ns > 0.0));
    assert!(sure, "the rates are doubtful, so they were kept only if RDK_FORCE is set");
}
